//! One shared registry for HTTP workers. No lock is held during model work.
use super::*;
use std::sync::{Mutex, MutexGuard};

#[derive(Default)]
pub(super) struct Registry {
    busy: usize,
    active: BTreeMap<CacheKey, (String, CancelToken)>,
    cache: BTreeMap<CacheKey, (String, RpcOutcome)>,
    order: VecDeque<CacheKey>,
}

fn lock(state: &Mutex<Registry>) -> MutexGuard<'_, Registry> {
    state.lock().unwrap_or_else(|e| e.into_inner())
}

fn error(code: i32, status: &'static str, message: &str) -> RpcOutcome {
    RpcOutcome::Error(RpcErrorPayload {
        code,
        status,
        message: message.to_owned(),
    })
}

fn conflict() -> RpcOutcome {
    error(
        -32009,
        "IDEMPOTENCY_CONFLICT",
        "idempotency_key reused with different parameters",
    )
}

// Release a slot even if a worker exits early. Completion and cancellation
// linearize under the same lock so acknowledged cancellations never get cached.
struct Running<'a> {
    registry: &'a Mutex<Registry>,
    key: Option<CacheKey>,
    finished: bool,
}

impl Drop for Running<'_> {
    fn drop(&mut self) {
        if !self.finished {
            let mut state = lock(self.registry);
            state.busy -= 1;
            if let Some(key) = &self.key {
                state.active.remove(key);
            }
        }
    }
}

impl ServiceEngine {
    fn cancel_request(&self, project: Option<&str>, params: &Value) -> RpcOutcome {
        let Some(method) = params
            .get("method")
            .and_then(Value::as_str)
            .filter(|name| SUPPORTED_METHODS.contains(name) && *name != "request.cancel")
        else {
            return RpcOutcome::Error(invalid_params("Specify the method of the active request"));
        };
        let Some(key) = params
            .get("idempotency_key")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty() && s.len() <= 128)
        else {
            return RpcOutcome::Error(invalid_params("Specify the active idempotency_key"));
        };
        let target = (
            project.map(str::to_owned),
            method.to_owned(),
            key.to_owned(),
        );
        let state = lock(&self.registry);
        let found = state.active.get(&target).is_some_and(|(_, token)| {
            token.cancel();
            true
        });
        RpcOutcome::Result(json!({"cancel_requested": found}))
    }

    pub(super) fn dispatch_method(
        &self,
        project: Option<&str>,
        method: &str,
        params: &Value,
        key: Option<String>,
        deadline: Option<Instant>,
    ) -> (RpcOutcome, bool) {
        if method == "request.cancel" {
            if key.is_some() {
                return (
                    RpcOutcome::Error(invalid_params("Put the target key in params only")),
                    false,
                );
            }
            return (self.cancel_request(project, params), false);
        }
        let serialized = params.to_string();
        if serialized.len() > self.max_input_bytes {
            return (
                error(
                    -32012,
                    "BUDGET_EXHAUSTED",
                    "Serialized params exceed the operator input limit",
                ),
                false,
            );
        }
        let key = key.map(|k| (project.map(str::to_owned), method.to_owned(), k));
        let digest = sha256_bytes(serialized.as_bytes()).to_string();
        let cancel = CancelToken::with_deadline(deadline);
        {
            let mut state = lock(&self.registry);
            if let Some(key) = &key {
                if let Some((prior, result)) = state.cache.get(key) {
                    return if prior == &digest {
                        (result.clone(), true)
                    } else {
                        (conflict(), false)
                    };
                }
                if let Some((prior, _)) = state.active.get(key) {
                    let issue = if prior == &digest {
                        error(
                            -32010,
                            "IN_PROGRESS",
                            "A matching request is running. Retry after completion",
                        )
                    } else {
                        conflict()
                    };
                    return (issue, false);
                }
            }
            if state.busy >= self.workers {
                return (
                    error(
                        -32011,
                        "OVERLOAD",
                        "All execution slots are busy. Retry later",
                    ),
                    false,
                );
            }
            if let Some(key) = &key {
                state
                    .active
                    .insert(key.clone(), (digest.clone(), cancel.clone()));
            }
            state.busy += 1;
        }
        let mut running = Running {
            registry: &self.registry,
            key,
            finished: false,
        };
        let result = execute_method(method, params, &self.backend, &cancel);
        let mut state = lock(&self.registry);
        let outcome = if deadline.is_some_and(|at| Instant::now() >= at) {
            error(-32004, "DEADLINE_EXCEEDED", "Request exceeded its deadline")
        } else if cancel.is_cancelled() {
            error(-32013, "CANCELLED", "Request cancelled")
        } else {
            result.map_or_else(RpcOutcome::Error, RpcOutcome::Result)
        };
        state.busy -= 1;
        running.finished = true;
        if let Some(key) = running.key.take() {
            state.active.remove(&key);
            if matches!(outcome, RpcOutcome::Result(_)) {
                if state.order.len() >= MAX_IDEMPOTENCY_CACHE
                    && let Some(oldest) = state.order.pop_front()
                {
                    state.cache.remove(&oldest);
                }
                state.order.push_back(key.clone());
                state.cache.insert(key, (digest, outcome.clone()));
            }
        }
        (outcome, false)
    }
}
