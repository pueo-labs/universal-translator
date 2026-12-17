//! Explicit, one-image inference. Only bounded local pixels reach the selected worker.
use super::*;
use base64::{Engine, engine::general_purpose::STANDARD};
use std::io::Cursor;

pub const MAX_PNG: usize = 8 * 1024 * 1024;

pub fn validate_png(bytes: &[u8]) -> UtResult<()> {
    let bad = || UtError::Usage("Choose a still PNG up to 8 MiB and 12 megapixels.".into());
    if bytes.len() > MAX_PNG {
        return Err(bad());
    }
    let mut reader = png::Decoder::new(Cursor::new(bytes))
        .read_info()
        .map_err(|_| bad())?;
    let i = reader.info();
    if i.animation_control.is_some()
        || i.width > 8192
        || i.height > 8192
        || i.width * i.height > 12_000_000
    {
        return Err(bad());
    }
    let mut frame = vec![
        0;
        reader
            .output_buffer_size()
            .filter(|n| *n <= 48_000_000)
            .ok_or_else(bad)?
    ];
    reader.next_frame(&mut frame).map_err(|_| bad())?;
    Ok(())
}

pub fn translate_image(
    png: &[u8],
    from: &str,
    to: &str,
    backend: &str,
    worker: &Path,
    cancel: &CancelToken,
) -> UtResult<(String, ModelExecutionInfo)> {
    ut_core::validate_lang_code(from, true)?;
    ut_core::validate_lang_code(to, false)?;
    if cancel.is_cancelled() {
        return Err(UtError::Cancelled);
    }
    let spec = if let Some(q) = backend.strip_prefix("index:") {
        ut_core::index::weights(q)?;
        ut_core::index::image_prompt(from, to)?;
        format!("index-vision:{q}")
    } else if backend.starts_with("ollama:") {
        backend.into()
    } else {
        return Err(UtError::Usage(
            "Choose Index-Translate with a vision projector or an installed Ollama vision model."
                .into(),
        ));
    };
    validate_png(png)?;
    let cfg = resolve_worker_config(worker, &spec, from, to)?;
    let mut sup = WorkerSupervisor::spawn_cancellable(&cfg, cancel)?;
    let translation = sup.translate_image(STANDARD.encode(png), from, to, cancel)?;
    Ok((translation, sup.model_info.clone()))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn invalid_pixels_or_wrong_model_stop_before_worker_launch() {
        let path = Path::new("not-launched");
        for spec in [
            "index:q4",
            "index:missing",
            "fake",
            "ollama:test",
            "hy-mt3:7b",
        ] {
            assert!(matches!(
                translate_image(b"bad", "en", "de", spec, path, &CancelToken::new()),
                Err(UtError::Usage(_))
            ));
        }
        let mut b = Vec::new();
        {
            let mut w = png::Encoder::new(&mut b, 1, 1)
                .write_header()
                .expect("header");
            w.write_image_data(&[0]).expect("pixel");
        }
        validate_png(&b).expect("valid");
        assert!(validate_png(&b[..36]).is_err());
        assert!(validate_png(&vec![0; MAX_PNG + 1]).is_err());
    }
}
