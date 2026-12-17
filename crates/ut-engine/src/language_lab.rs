//! Compositional language induction. Only the generator and scorer see the key.
//! Both the written and printed tasks pass opaque forms to the same learner.
use super::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;

type Utterance = [String; 4];
type Scene = [&'static str; 4];
type Lesson = (Utterance, Scene);
const ROLES: [&str; 4] = ["agent", "action", "object", "number"];
const VOCAB: [&[&str]; 4] = [
    &["fox", "owl", "hare"],
    &["find", "carry", "hide"],
    &["shell", "leaf", "stone"],
    &["one", "many"],
];

struct Sampler(u64);
impl Sampler {
    fn mix<T>(&mut self, list: &mut [T]) {
        for i in (1..list.len()).rev() {
            self.0 = self
                .0
                .wrapping_mul(6364136223846793005)
                .wrapping_add(1442695040888963407);
            list.swap(i, ((self.0 >> 32) as usize) % (i + 1));
        }
    }
}

struct Trial {
    lessons: Vec<Lesson>,
    questions: Vec<Utterance>,
    answers: Vec<Option<Scene>>,
    order: [usize; 4],
}

fn generate(seed: u64) -> Trial {
    let mut rng = Sampler(seed);
    let mut order = [0, 1, 2, 3];
    rng.mix(&mut order);
    let mut syllables: Vec<_> = "bdghklmnprst"
        .chars()
        .flat_map(|c| "aeiou".chars().map(move |v| format!("{c}{v}")))
        .collect();
    rng.mix(&mut syllables);
    let mut lessons = Vec::new();
    let mut questions = Vec::new();
    let mut answers = Vec::new();
    for i in 0..54 {
        let indices = [i % 3, i / 3 % 3, i / 9 % 3, i / 27];
        let scene = std::array::from_fn(|j| VOCAB[j][indices[j]]);
        let line = order.map(|j| syllables[j * 3 + indices[j]].clone());
        // Teach individual contrasts. Entire combinations are sequestered.
        if indices.iter().filter(|n| **n != 0).count() <= 1 {
            lessons.push((line, scene));
        } else {
            questions.push(line);
            answers.push(Some(scene));
        }
    }
    rng.mix(&mut lessons[1..]);
    for novel in ["?", syllables[24].as_str()] {
        let mut unseen = questions[0].clone();
        unseen[1] = novel.into();
        questions.push(unseen);
        answers.push(None);
    }
    Trial {
        lessons,
        questions,
        answers,
        order,
    }
}

#[derive(Default, Clone)]
struct Grammar {
    roles: [usize; 4],
    meanings: BTreeMap<String, &'static str>,
}

impl Grammar {
    fn accept(&mut self, (line, scene): &Lesson) -> bool {
        for (i, token) in line.iter().enumerate() {
            let meaning = scene[self.roles[i]];
            if let Some(old) = self.meanings.get(token) {
                if *old != meaning {
                    return false;
                }
            } else if self.meanings.values().any(|v| *v == meaning) {
                return false;
            } else {
                self.meanings.insert(token.clone(), meaning);
            }
        }
        true
    }

    fn read(&self, line: &Utterance) -> Option<Scene> {
        let mut scene = [""; 4];
        for (i, token) in line.iter().enumerate() {
            let concept = *self.meanings.get(token)?;
            let slot = self.roles[i];
            if !VOCAB[slot].contains(&concept) {
                return None;
            }
            scene[slot] = concept;
        }
        Some(scene)
    }
}

fn hypotheses() -> Vec<Grammar> {
    let mut grammars = Vec::new();
    for i in 0..256 {
        let roles = [i % 4, i / 4 % 4, i / 16 % 4, i / 64];
        if (0..4).all(|r| roles.contains(&r)) {
            grammars.push(Grammar {
                roles,
                ..Default::default()
            })
        }
    }
    grammars
}

struct Learner {
    hypotheses: Vec<Grammar>,
    selected: Vec<usize>,
}
impl Learner {
    // Prefer an example that isolates a previously untested position.
    // Only the surface forms are visible when choosing which label to ask for.
    fn next(&self, forms: &[Utterance]) -> Option<usize> {
        let Some(&first) = self.selected.first() else {
            return (!forms.is_empty()).then_some(0);
        };
        (0..forms.len())
            .filter(|i| !self.selected.contains(i))
            .max_by_key(|&i| {
                let mut diversity = 0;
                for pos in 0..4 {
                    if forms[i][pos] == forms[first][pos] {
                        continue;
                    }
                    let mut plausible = [false; 4];
                    for g in &self.hypotheses {
                        plausible[g.roles[pos]] = true;
                    }
                    diversity += plausible.iter().filter(|v| **v).count();
                }
                diversity
            })
    }
    fn teach(&mut self, index: usize, label: &Lesson) {
        self.selected.push(index);
        self.hypotheses.retain_mut(|g| g.accept(label));
    }
    fn predict(&self, question: &Utterance) -> Option<Scene> {
        let first = self.hypotheses.first()?.read(question)?;
        self.hypotheses
            .iter()
            .all(|g| g.read(question) == Some(first))
            .then_some(first)
    }
}

// A generated page contains fixed, separated cells. The reader uses only the
// pixels of each cell, with no sidecar, label ordering or external font.
const CELL: usize = 20;
const WIDTH: usize = CELL * 4;
fn page(lines: &[Utterance], seed: u64) -> UtResult<Vec<u8>> {
    let mut forms = (1..256u16).collect::<Vec<_>>();
    Sampler(seed.wrapping_add(33)).mix(&mut forms);
    let mut glyphs = BTreeMap::new();
    let mut pixels = vec![255u8; WIDTH * CELL * lines.len()];
    for (row, line) in lines.iter().enumerate() {
        for (col, word) in line.iter().enumerate() {
            let next = forms[glyphs.len()];
            let shape = *glyphs.entry(word).or_insert(next);
            for y in 0..4 {
                for x in 0..4 {
                    if shape & (1 << (y * 2 + x.min(3 - x))) == 0 {
                        continue;
                    }
                    for dy in 0..4 {
                        let offset = (row * CELL + 2 + y * 4 + dy) * WIDTH + col * CELL + 2 + x * 4;
                        pixels[offset..offset + 4].fill(25);
                    }
                }
            }
        }
    }
    let mut data = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut data, WIDTH as u32, (lines.len() * CELL) as u32);
        encoder.set_color(png::ColorType::Grayscale);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder
            .write_header()
            .map_err(|e| UtError::Internal(e.to_string()))?;
        writer
            .write_image_data(&pixels)
            .map_err(|e| UtError::Internal(e.to_string()))?;
    }
    Ok(data)
}

fn read_page(bytes: &[u8], count: usize) -> UtResult<Vec<Utterance>> {
    let invalid = || UtError::Usage("Unreadable generated page.".into());
    let mut reader = png::Decoder::new(Cursor::new(bytes))
        .read_info()
        .map_err(|_| invalid())?;
    let mut pixels = vec![0; count * CELL * WIDTH];
    let meta = reader.next_frame(&mut pixels).map_err(|_| invalid())?;
    if meta.width != WIDTH as u32
        || meta.height as usize != count * CELL
        || meta.color_type != png::ColorType::Grayscale
        || meta.bit_depth != png::BitDepth::Eight
    {
        return Err(invalid());
    }
    Ok((0..count)
        .map(|row| {
            std::array::from_fn(|col| {
                let mut mask = 0u16;
                for y in 0..4 {
                    for x in 0..4 {
                        let pos = (row * CELL + 4 + y * 4) * WIDTH + col * CELL + 4 + x * 4;
                        mask = (mask << 1) | u16::from(pixels[pos] < 128);
                    }
                }
                format!("{mask:04x}")
            })
        })
        .collect())
}

#[derive(Default, Serialize)]
struct Score {
    correct: usize,
    wrong: usize,
    abstained: usize,
    controls_withheld: usize,
    controls_guessed: usize,
}

impl Score {
    fn record(&mut self, expected: Option<Scene>, guess: Option<Scene>) {
        match (expected, guess) {
            (None, None) => self.controls_withheld += 1,
            (None, Some(_)) => self.controls_guessed += 1,
            (Some(_), None) => self.abstained += 1,
            (Some(a), Some(b)) if a == b => self.correct += 1,
            _ => self.wrong += 1,
        }
    }
}

pub fn evaluate(seed: u64, seeds: usize, out: Option<&Path>) -> UtResult<Value> {
    if !(1..=1000).contains(&seeds) {
        return Err(UtError::Usage("Choose 1 to 1,000 seeds.".into()));
    }
    let _lock = out
        .map(|p| discovery::study::prepare(p, ".ut-lab-v1", false))
        .transpose()?;
    let mut curves: [BTreeMap<usize, Score>; 2] = Default::default();
    let mut orders = HashSet::new();
    let mut fixed = Score::default();
    let mut conflict = Score::default();
    let mut sample = Value::Null;
    for offset in 0..seeds {
        let id = seed.wrapping_add(offset as u64);
        let trial = generate(id);
        orders.insert(trial.order);
        // A fixed budget comparison uses the same shuffled lessons. First four
        // in display order versus four selected from the unlabelled prompts.
        let mut baseline = Learner {
            hypotheses: hypotheses(),
            selected: vec![],
        };
        for (index, lesson) in trial.lessons.iter().take(4).enumerate() {
            baseline.teach(index, lesson);
        }
        for (q, &expected) in trial.questions.iter().zip(&trial.answers) {
            fixed.record(expected, baseline.predict(q));
        }
        // A tempting second gloss for the very same form makes the simple
        // one-to-one grammar inconsistent. A safe learner must stop guessing.
        let mut false_pair = trial.lessons[0].clone();
        false_pair.1[0] = VOCAB[0][1];
        baseline.teach(trial.lessons.len(), &false_pair);
        for q in &trial.questions {
            conflict.record(None, baseline.predict(q));
        }
        let rows = trial
            .lessons
            .iter()
            .map(|l| l.0.clone())
            .chain(trial.questions.iter().cloned())
            .collect::<Vec<_>>();
        let image = page(&rows, id)?;
        let scanned = read_page(&image, rows.len())?;
        for (mode, forms) in [&rows, &scanned].iter().enumerate() {
            let (prompts, questions) = forms.split_at(trial.lessons.len());
            let mut solver = Learner {
                hypotheses: hypotheses(),
                selected: vec![],
            };
            loop {
                let count = solver.selected.len();
                if [0, 1, 2, 4, 8].contains(&count) {
                    let guesses = questions
                        .iter()
                        .map(|q| solver.predict(q))
                        .collect::<Vec<_>>();
                    let score = curves[mode].entry(count).or_default();
                    for (&expected, &guess) in trial.answers.iter().zip(&guesses) {
                        score.record(expected, guess);
                    }
                    if offset == 0 && mode == 0 && count == 8 {
                        sample = json!({"input":questions[0],"predicted":guesses[0],"expected":trial.answers[0],
                            "order":trial.order.map(|i|ROLES[i]),"lesson_indices":solver.selected});
                        if let Some(dir) = out {
                            for (file, data) in [
                                ("lessons.json", json!(trial.lessons)),
                                ("questions.json", json!(questions)),
                                ("predictions.json", json!(guesses)),
                                ("answers.json", json!(trial.answers)),
                            ] {
                                discovery::study::publish(
                                    &dir.join(file),
                                    &serde_json::to_vec_pretty(&data)?,
                                )?;
                            }
                            discovery::study::publish(&dir.join("page.png"), &image)?;
                        }
                    }
                }
                let Some(next) = solver.next(prompts) else {
                    break;
                };
                solver.teach(next, &(prompts[next].clone(), trial.lessons[next].1));
            }
        }
    }
    let report = json!({"schema_version":1,"seed":seed,"seeds":seeds,"word_orders":orders.len(),
        "fixed_four":fixed,"conflicting_gloss":conflict,"roles":ROLES,"text":curves[0],"printed":curves[1],"sample":sample});
    if let Some(dir) = out {
        discovery::study::publish(
            &dir.join("scores.json"),
            &serde_json::to_vec_pretty(&report)?,
        )?;
    }
    Ok(report)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn learning_requires_contrasts_and_never_guesses_damaged_text() {
        let result = evaluate(12, 24, None).expect("local benchmark");
        for mode in ["text", "printed"] {
            assert_eq!(result[mode]["0"]["abstained"], 46 * 24);
            assert_eq!(result[mode]["8"]["correct"], 46 * 24);
            assert_eq!(result[mode]["8"]["controls_withheld"], 48);
            assert_eq!(result[mode]["8"]["wrong"], 0);
        }
        assert_eq!(result["conflicting_gloss"]["controls_withheld"], 24 * 48);
        assert_eq!(result["fixed_four"]["wrong"], 0);
        assert!(evaluate(1, 0, None).is_err());
        assert!(read_page(b"bad", 1).is_err());
    }
    #[test]
    fn contradictory_lessons_do_not_create_phantom_confidence() {
        let t = generate(99);
        let mut solver = Learner {
            hypotheses: hypotheses(),
            selected: vec![],
        };
        for (n, l) in t.lessons.iter().enumerate() {
            solver.teach(n, l);
        }
        assert_eq!(solver.hypotheses.len(), 1);
        solver.teach(8, &(t.lessons[0].0.clone(), t.lessons[1].1));
        assert!(solver.predict(&t.questions[0]).is_none());
    }
}
