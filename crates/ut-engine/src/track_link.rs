//! Link per-frame sign readings into a clip track. Reads JSON only: no decoding and no OCR.
use crate::track::{Block, MAX_PACKET_BYTES, Mode, Track, line_ok};
use serde::{Deserialize, Serialize};
use std::{fs::File, io::Read, path::Path};
use ut_core::{UtError, UtResult};

/// A box continues a sign when the text matches and the overlap is at least this.
pub const LINK_IOU: f64 = 0.35;
/// Two candidates this close in overlap are never told apart by position.
pub const AMBIGUITY_MARGIN: f64 = 0.05;
/// A sign keeps its block until the overlap with the block's rect falls below this.
pub const BLOCK_DRIFT_IOU: f64 = 0.6;
pub const MAX_FRAMES: usize = 20_000;
pub const MAX_BOXES: usize = 64;
pub const MAX_FRAMES_BYTES: usize = 8 * 1024 * 1024;
const MAX_BLOCKS: usize = 512;
const MAX_END_MS: u64 = 86_400_000;

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FramesPacket {
    pub schema_version: u32,
    pub source_sha256: ut_core::ContentHash,
    pub recognizer: String,
    pub width: u32,
    pub height: u32,
    pub frames: Vec<Frame>,
    /// End of the last frame.
    pub end_ms: u64,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Frame {
    pub at_ms: u64,
    /// The reader decided that this frame starts a new shot.
    #[serde(default)]
    pub cut: bool,
    pub boxes: Vec<FrameBox>,
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct FrameBox {
    pub text: String,
    pub rect: [u32; 4],
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct LinkReport {
    pub frames: usize,
    pub shots: usize,
    pub occurrences: usize,
    pub blocks: usize,
    /// Position matches refused because two same-text candidates were too close to call.
    pub ambiguous_position_refused: usize,
    /// Boxes after a cut whose text matched earlier signs without a unique pairing.
    pub ambiguous_cut_refused: usize,
    pub signs: Vec<SignReport>,
}

#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
pub struct SignReport {
    pub occurrence: String,
    pub text: String,
    pub first_ms: u64,
    pub last_ms: u64,
    pub blocks: usize,
    /// `"text"` when the sign was recognized again after a cut by its unique text.
    pub cut_link: Option<&'static str>,
}

struct Sign {
    key: String,
    text: String,
    shot: usize,
    rect: [u32; 4],
    seen: usize,
    first_ms: u64,
    last_ms: u64,
    cut_link: bool,
    blocks: usize,
    open: usize,
}

fn usage<T>(message: impl Into<String>) -> UtResult<T> {
    Err(UtError::Usage(message.into()))
}

fn normalize(text: &str) -> String {
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn iou(a: [u32; 4], b: [u32; 4]) -> f64 {
    let span = |a0: u32, an: u32, b0: u32, bn: u32| {
        (u128::from(a0) + u128::from(an))
            .min(u128::from(b0) + u128::from(bn))
            .saturating_sub(u128::from(a0.max(b0)))
    };
    let area = |r: [u32; 4]| u128::from(r[2]) * u128::from(r[3]);
    let shared = span(a[0], a[2], b[0], b[2]) * span(a[1], a[3], b[1], b[3]);
    shared as f64 / (area(a) + area(b) - shared) as f64
}

impl FramesPacket {
    fn validate(&self) -> UtResult<()> {
        if self.schema_version != 1
            || self.frames.is_empty()
            || self.frames.len() > MAX_FRAMES
            || !line_ok(&self.recognizer)
        {
            return usage(
                "Expected a v1 frames packet of 1 to 20000 frames with recognition provenance.",
            );
        }
        let mut last = None;
        for f in &self.frames {
            let boxes_ok = f.boxes.len() <= MAX_BOXES
                && f.boxes.iter().all(|b| {
                    let [x, y, dx, dy] = b.rect;
                    line_ok(&b.text)
                        && dx > 0
                        && dy > 0
                        && x.checked_add(dx).is_some_and(|right| right <= self.width)
                        && y.checked_add(dy)
                            .is_some_and(|bottom| bottom <= self.height)
                });
            if last.is_some_and(|t| f.at_ms <= t) || !boxes_ok {
                return usage(format!(
                    "Invalid frame at {} ms. Check strictly increasing times, at most 64 boxes, line text and bounds.",
                    f.at_ms
                ));
            }
            last = Some(f.at_ms);
        }
        if last.is_some_and(|t| self.end_ms <= t) || self.end_ms > MAX_END_MS {
            return usage("Expected end_ms after the last frame and within 24 hours.");
        }
        Ok(())
    }
}

/// Read a frames packet and link it. The source must be the file the reader saw.
pub fn link_file(frames: &Path, source: &Path) -> UtResult<(Track, LinkReport)> {
    let mut bytes = Vec::new();
    File::open(frames)?
        .take(MAX_FRAMES_BYTES as u64 + 1)
        .read_to_end(&mut bytes)?;
    if bytes.len() > MAX_FRAMES_BYTES {
        return usage("Frames packets must be under 8 MiB.");
    }
    let packet: FramesPacket = serde_json::from_slice(&bytes)?;
    let linked = link(&packet)?;
    if !source.is_file() || ut_core::sha256_file(source)? != packet.source_sha256 {
        return Err(UtError::UnsupportedInput {
            code: "SOURCE_CHANGED".into(),
            message: "Choose the original media for these frames.".into(),
        });
    }
    Ok(linked)
}

/// Deterministic for any order of boxes within a frame.
pub fn link(packet: &FramesPacket) -> UtResult<(Track, LinkReport)> {
    packet.validate()?;
    let mut signs: Vec<Sign> = Vec::new();
    let mut drafts: Vec<(usize, Block)> = Vec::new();
    let (mut shot, mut position_refused, mut cut_refused) = (0, 0, 0);
    for (i, frame) in packet.frames.iter().enumerate() {
        let end = packet.frames.get(i + 1).map_or(packet.end_ms, |f| f.at_ms);
        let cut = i > 0 && frame.cut;
        shot += usize::from(cut);
        let mut boxes: Vec<_> = frame
            .boxes
            .iter()
            .map(|b| (b, normalize(&b.text)))
            .collect();
        boxes.sort_by_key(|(b, _)| ([b.rect[1], b.rect[0], b.rect[2], b.rect[3]], &b.text));
        boxes.dedup_by(|a, b| a.0.rect == b.0.rect && a.0.text == b.0.text);
        let mut target = vec![None; boxes.len()];

        // Within a shot, the best overlap wins unless a rival is too close to call.
        let mut edges = Vec::new();
        for (s, sign) in signs.iter().enumerate().filter(|(_, s)| s.shot == shot) {
            for (b, (reading, key)) in boxes.iter().enumerate() {
                let overlap = iou(sign.rect, reading.rect);
                if sign.key == *key && overlap >= LINK_IOU {
                    edges.push((overlap, s, b));
                }
            }
        }
        edges.sort_by(|a, b| b.0.total_cmp(&a.0).then((a.1, a.2).cmp(&(b.1, b.2))));
        let mut used_sign = vec![false; signs.len()];
        let mut used_box = vec![false; boxes.len()];
        for (n, &(overlap, s, b)) in edges.iter().enumerate() {
            if used_sign[s] || used_box[b] {
                continue;
            }
            let rivals: Vec<_> = edges[n + 1..]
                .iter()
                .filter(|r| {
                    (r.1 == s || r.2 == b)
                        && !used_sign[r.1]
                        && !used_box[r.2]
                        && overlap - r.0 <= AMBIGUITY_MARGIN
                })
                .collect();
            if rivals.is_empty() {
                target[b] = Some(s);
            } else {
                position_refused += 1;
            }
            for &(_, s, b) in rivals.into_iter().chain([&(overlap, s, b)]) {
                used_sign[s] = true;
                used_box[b] = true;
            }
        }

        // Across a cut, only a text that is unique on both sides names the same sign.
        if cut {
            for b in 0..boxes.len() {
                let key = &boxes[b].1;
                let mut before =
                    (0..signs.len()).filter(|&s| signs[s].shot + 1 == shot && signs[s].key == *key);
                let same = boxes.iter().filter(|other| other.1 == *key).count();
                match (before.next(), before.next(), same) {
                    (None, ..) => {}
                    (Some(s), None, 1) => target[b] = Some(s),
                    _ => cut_refused += 1,
                }
            }
        }

        for (b, (reading, key)) in boxes.into_iter().enumerate() {
            let s = target[b].unwrap_or(signs.len());
            if s == signs.len() {
                signs.push(Sign {
                    key,
                    text: reading.text.clone(),
                    shot,
                    rect: reading.rect,
                    seen: i,
                    first_ms: frame.at_ms,
                    last_ms: end,
                    cut_link: false,
                    blocks: 0,
                    open: 0,
                });
            }
            let sign = &mut signs[s];
            let relinked = sign.shot != shot;
            if sign.blocks > 0
                && !relinked
                && sign.seen + 1 == i
                && drafts[sign.open]
                    .1
                    .rect
                    .is_some_and(|r| iou(r, reading.rect) >= BLOCK_DRIFT_IOU)
            {
                drafts[sign.open].1.end_ms = Some(end);
            } else {
                if drafts.len() == MAX_BLOCKS {
                    return usage(
                        "These frames need more than 512 blocks. Link a shorter clip or sample fewer frames.",
                    );
                }
                sign.blocks += 1;
                sign.open = drafts.len();
                drafts.push((
                    s,
                    Block {
                        id: format!("o{}-{}", s + 1, sign.blocks),
                        text: Some(reading.text.clone()),
                        rect: Some(reading.rect),
                        start_ms: Some(frame.at_ms),
                        end_ms: Some(end),
                        speaker: None,
                        occurrence: Some(format!("o{}", s + 1)),
                    },
                ));
            }
            sign.cut_link |= relinked;
            sign.shot = shot;
            sign.rect = reading.rect;
            sign.seen = i;
            sign.last_ms = end;
        }
    }
    if drafts.is_empty() {
        return usage("These frames contain no boxes to link.");
    }
    // Drafts are created in time order. A stable sort fixes the order within one frame.
    drafts.sort_by_key(|(s, block)| (block.start_ms, *s));
    let track = Track {
        schema_version: 1,
        mode: Mode::Clip,
        source_sha256: packet.source_sha256.clone(),
        recognizer: packet.recognizer.clone(),
        width: Some(packet.width),
        height: Some(packet.height),
        blocks: drafts.into_iter().map(|(_, block)| block).collect(),
    };
    track.validate()?;
    if serde_json::to_vec(&track)?.len() > MAX_PACKET_BYTES {
        return usage("The linked track would exceed 1 MiB. Link a shorter clip.");
    }
    let report = LinkReport {
        frames: packet.frames.len(),
        shots: shot + 1,
        occurrences: signs.len(),
        blocks: track.blocks.len(),
        ambiguous_position_refused: position_refused,
        ambiguous_cut_refused: cut_refused,
        signs: signs
            .into_iter()
            .enumerate()
            .map(|(s, sign)| SignReport {
                occurrence: format!("o{}", s + 1),
                text: sign.text,
                first_ms: sign.first_ms,
                last_ms: sign.last_ms,
                blocks: sign.blocks,
                cut_link: sign.cut_link.then_some("text"),
            })
            .collect(),
    };
    Ok((track, report))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const SOURCE: &[u8] = b"synthetic frame source";
    /// One synthetic frame: time, cut flag and (true sign, text, rect) for each visible sign.
    type Scene = Vec<(u64, bool, Vec<(&'static str, &'static str, [u32; 4])>)>;

    /// Two "Gate 7" signs pan one pixel per frame. The lower one is covered for 20 frames.
    /// After the cut a single "Gate 7" stands exactly where the upper sign was last seen.
    fn gates() -> Scene {
        (0..80u32)
            .map(|i| {
                let mut seen = Vec::new();
                if i < 60 {
                    seen.push(("o1", "Gate 7", [40 + i, 50, 120, 40]));
                    if !(20..40).contains(&i) {
                        seen.push(("o2", "Gate 7", [300 + i, 150, 120, 40]));
                    }
                } else {
                    seen.push(("o3", "GATE  7", [99, 50, 120, 40]));
                }
                (u64::from(i) * 40, i == 60, seen)
            })
            .collect()
    }

    fn packet(scene: &Scene, shuffle: u64) -> Value {
        let frames: Vec<_> = scene
            .iter()
            .enumerate()
            .map(|(i, (at, cut, seen))| {
                let mut boxes: Vec<_> = seen
                    .iter()
                    .map(|(_, text, rect)| json!({"text": text, "rect": rect}))
                    .collect();
                let turn = (shuffle as usize * (i + 1)) % boxes.len().max(1);
                boxes.rotate_left(turn);
                if shuffle % 2 == 1 {
                    boxes.reverse();
                }
                let mut frame = json!({"at_ms": at, "boxes": boxes});
                if *cut {
                    frame["cut"] = true.into();
                }
                frame
            })
            .collect();
        let end = scene.last().expect("frames").0 + 40;
        json!({"schema_version": 1, "source_sha256": ut_core::sha256_bytes(SOURCE),
            "recognizer": "synthetic reader", "width": 640, "height": 240,
            "frames": frames, "end_ms": end})
    }

    fn run(value: &Value) -> UtResult<(Track, LinkReport)> {
        link(&serde_json::from_value(value.clone())?)
    }

    fn linked(scene: &Scene, shuffle: u64) -> (Track, LinkReport) {
        run(&packet(scene, shuffle)).expect("link")
    }

    fn refused(value: &Value) -> String {
        match run(value) {
            Err(e) => e.to_string(),
            Ok(_) => panic!("accepted {value}"),
        }
    }

    fn sign(track: &Track, index: usize) -> &str {
        track.blocks[index].occurrence.as_deref().expect("sign")
    }

    #[test]
    fn same_word_signs_keep_their_identity_through_occlusion_and_lose_it_at_a_cut() {
        let (track, report) = linked(&gates(), 0);
        let rows: Vec<_> = track
            .blocks
            .iter()
            .map(|b| (b.id.as_str(), b.start_ms, b.end_ms, b.rect.map(|r| r[0])))
            .collect();
        assert_eq!(
            rows,
            [
                ("o1-1", Some(0), Some(1240), Some(40)),
                ("o2-1", Some(0), Some(800), Some(300)),
                ("o1-2", Some(1240), Some(2400), Some(71)),
                ("o2-2", Some(1600), Some(2400), Some(340)),
                ("o3-1", Some(2400), Some(3200), Some(99)),
            ]
        );
        assert_eq!(
            (
                report.frames,
                report.shots,
                report.occurrences,
                report.blocks
            ),
            (80, 2, 3, 5)
        );
        assert_eq!(
            (
                report.ambiguous_position_refused,
                report.ambiguous_cut_refused
            ),
            (0, 1)
        );
        assert_eq!(report.signs[1].first_ms, 0);
        assert_eq!(report.signs[1].last_ms, 2400);
        assert_eq!(report.signs[2].text, "GATE  7");
        assert!(report.signs.iter().all(|s| s.cut_link.is_none()));
        // The written track is a valid replay packet without any unknown field.
        let text = serde_json::to_string(&track).expect("json");
        let reopened: Track = serde_json::from_str(&text).expect("reopen");
        reopened.validate().expect("valid");
        assert_eq!(reopened.occurrence_blocks("o2"), [1, 3]);
    }

    #[test]
    fn box_order_within_a_frame_never_changes_the_output() {
        let scene = gates();
        let text = |shuffle| {
            let (track, report) = linked(&scene, shuffle);
            serde_json::to_string(&(track, report)).expect("json")
        };
        let first = text(0);
        for shuffle in 1..8 {
            assert_eq!(text(shuffle), first, "shuffle {shuffle}");
        }
        // A reading reported twice is one sign.
        let mut twice = packet(&scene, 0);
        let copy = twice["frames"][3]["boxes"][0].clone();
        twice["frames"][3]["boxes"]
            .as_array_mut()
            .expect("boxes")
            .push(copy);
        let (track, report) = run(&twice).expect("link");
        assert_eq!(
            serde_json::to_string(&(track, report)).expect("json"),
            first
        );
    }

    #[test]
    fn every_seek_shows_exactly_the_visible_signs() {
        let scene = gates();
        let (track, _) = linked(&scene, 3);
        let forward = scene.iter();
        let backward = scene.iter().rev();
        for (at, _, seen) in forward.chain(backward) {
            for t in [*at, at + 39] {
                let mut shown: Vec<_> = track
                    .active(t)
                    .map(|i| {
                        let rect = track.blocks[i].rect.expect("rect");
                        let truth = seen.iter().find(|s| s.0 == sign(&track, i));
                        let truth = truth.unwrap_or_else(|| panic!("stale overlay at {t}"));
                        assert!(iou(rect, truth.2) >= BLOCK_DRIFT_IOU, "{t}");
                        truth.0
                    })
                    .collect();
                shown.sort_unstable();
                let truth: Vec<_> = seen.iter().map(|s| s.0).collect();
                assert_eq!(shown, truth, "at {t}");
            }
        }
        // Hidden: only the upper sign. After the cut: nothing from the first shot.
        assert_eq!(
            track
                .active(1000)
                .map(|i| sign(&track, i))
                .collect::<Vec<_>>(),
            ["o1"]
        );
        assert_eq!(
            track
                .active(2400)
                .map(|i| sign(&track, i))
                .collect::<Vec<_>>(),
            ["o3"]
        );
        assert_eq!(track.active(3200).count(), 0);
    }

    #[test]
    fn an_occurrence_selects_its_blocks_before_and_after_occlusion_only() {
        let scene = gates();
        let (track, _) = linked(&scene, 0);
        let chosen = track.occurrence_blocks("o2");
        assert_eq!(chosen.len(), 2);
        assert!(track.occurrence_blocks("o2-1").is_empty());
        assert!(track.occurrence_blocks("o9").is_empty());
        for (at, _, seen) in &scene {
            let hit: Vec<_> = track.active(*at).filter(|i| chosen.contains(i)).collect();
            assert_eq!(
                hit.len(),
                usize::from(seen.iter().any(|s| s.0 == "o2")),
                "{at}"
            );
            assert!(
                hit.iter()
                    .all(|&i| track.blocks[i].text.as_deref() == Some("Gate 7"))
            );
        }
        let others = (0..track.blocks.len()).filter(|i| !chosen.contains(i));
        assert_eq!(
            others.map(|i| sign(&track, i)).collect::<Vec<_>>(),
            ["o1", "o1", "o3"]
        );
    }

    #[test]
    fn a_unique_text_names_the_same_sign_after_a_cut() {
        let scene: Scene = (0..10u32)
            .map(|i| {
                let seen = if i < 5 {
                    vec![
                        ("o1", "Exit 2", [10, 10, 100, 30]),
                        ("o2", "Gate 7", [10, 100, 120, 40]),
                    ]
                } else {
                    vec![
                        ("o3", "Gate 7", [10, 100, 120, 40]),
                        ("o4", "Gate 7", [400, 100, 120, 40]),
                        ("o1", " exit  2", [300, 180, 100, 30]),
                        ("o5", "Lift", [500, 10, 60, 30]),
                    ]
                };
                (u64::from(i) * 40, i == 5, seen)
            })
            .collect();
        for shuffle in 0..4 {
            let (track, report) = linked(&scene, shuffle);
            let ids: Vec<_> = track.blocks.iter().map(|b| b.id.as_str()).collect();
            assert_eq!(ids, ["o1-1", "o2-1", "o1-2", "o3-1", "o4-1", "o5-1"]);
            assert_eq!(track.blocks[2].text.as_deref(), Some(" exit  2"));
            assert_eq!(track.blocks[2].rect, Some([300, 180, 100, 30]));
            assert_eq!(track.blocks[2].start_ms, Some(200));
            assert_eq!(track.blocks[0].end_ms, Some(200));
            let links: Vec<_> = report.signs.iter().map(|s| s.cut_link).collect();
            assert_eq!(links, [Some("text"), None, None, None, None]);
            assert_eq!((report.shots, report.ambiguous_cut_refused), (2, 2));
            assert_eq!(
                (report.signs[0].first_ms, report.signs[0].last_ms),
                (0, 400)
            );
            for (at, _, seen) in &scene {
                let mut shown: Vec<_> = track.active(*at).map(|i| sign(&track, i)).collect();
                shown.sort_unstable();
                let mut truth: Vec<_> = seen.iter().map(|s| s.0).collect();
                truth.sort_unstable();
                assert_eq!(shown, truth);
            }
        }
    }

    #[test]
    fn position_never_guesses_between_two_candidates() {
        let gate = |x: u32| ("", "Gate 7", [x, 100, 100, 40]);
        let scene: Scene = vec![
            (0, false, vec![gate(100)]),
            (40, false, vec![gate(80), gate(120)]),
            (80, false, vec![gate(100)]),
            (120, false, vec![gate(400)]),
            // A first-frame cut flag opens the first shot and changes nothing.
        ];
        let mut value = packet(&scene, 0);
        value["frames"][0]["cut"] = true.into();
        let (track, report) = run(&value).expect("link");
        let rows: Vec<_> = track
            .blocks
            .iter()
            .map(|b| (b.id.as_str(), b.start_ms, b.end_ms))
            .collect();
        // Both boxes overlap the first sign equally, so each is new. The first sign then
        // returns to its own place, and a far box is another sign.
        assert_eq!(
            rows,
            [
                ("o1-1", Some(0), Some(40)),
                ("o2-1", Some(40), Some(80)),
                ("o3-1", Some(40), Some(80)),
                ("o1-2", Some(80), Some(120)),
                ("o4-1", Some(120), Some(160)),
            ]
        );
        assert_eq!((report.shots, report.ambiguous_position_refused), (1, 1));
        assert_eq!(iou([0, 0, 10, 10], [20, 20, 10, 10]), 0.0);
        assert_eq!(
            iou([0, 0, u32::MAX, u32::MAX], [0, 0, u32::MAX, u32::MAX]),
            1.0
        );
    }

    #[test]
    fn invalid_frames_are_refused() {
        let scene = gates();
        let good = packet(&scene, 0);
        let edit = |change: &dyn Fn(&mut Value)| {
            let mut value = good.clone();
            change(&mut value);
            refused(&value)
        };
        let times = edit(&|v| v["frames"][5]["at_ms"] = 160.into());
        assert!(times.contains("Invalid frame at 160 ms"), "{times}");
        for rect in [
            [521, 50, 120, 40],
            [40, 201, 120, 40],
            [40, 50, 0, 40],
            [u32::MAX, 0, 9, 9],
        ] {
            let outside = edit(&|v| v["frames"][0]["boxes"][0]["rect"] = json!(rect));
            assert!(outside.contains("Invalid frame at 0 ms"), "{outside}");
        }
        let crowded = edit(&|v| {
            v["frames"][2]["boxes"] = (0..65)
                .map(|x| json!({"text": "A", "rect": [x, 0, 9, 9]}))
                .collect();
        });
        assert!(crowded.contains("at most 64 boxes"), "{crowded}");
        assert!(edit(&|v| v["frames"][0]["boxes"][0]["text"] = " ".into()).contains("line text"));
        assert!(edit(&|v| v["schema_version"] = 2.into()).contains("v1 frames packet"));
        assert!(edit(&|v| v["frames"] = json!([])).contains("v1 frames packet"));
        assert!(edit(&|v| v["recognizer"] = "".into()).contains("v1 frames packet"));
        assert!(edit(&|v| v["end_ms"] = 3160.into()).contains("end_ms"));
        assert!(edit(&|v| v["end_ms"] = 86_400_001.into()).contains("end_ms"));
        let empty = edit(&|v| {
            for f in v["frames"].as_array_mut().expect("frames") {
                f["boxes"] = json!([]);
            }
        });
        assert!(empty.contains("no boxes"), "{empty}");
        for unknown in [
            edit(&|v| v["fps"] = 25.into()),
            edit(&|v| v["frames"][0]["shot"] = 1.into()),
            edit(&|v| v["frames"][0]["boxes"][0]["confidence"] = 1.into()),
        ] {
            assert!(unknown.contains("unknown field"), "{unknown}");
        }
    }

    #[test]
    fn oversized_results_are_refused() {
        let frames = |count: u32, text: &dyn Fn(u32) -> String| {
            let frames: Vec<_> = (0..count)
                .map(|i| json!({"at_ms": i, "boxes": [{"text": text(i), "rect": [0, 0, 9, 9]}]}))
                .collect();
            json!({"schema_version": 1, "source_sha256": ut_core::sha256_bytes(SOURCE),
                "recognizer": "synthetic reader", "width": 9, "height": 9,
                "frames": frames, "end_ms": count})
        };
        let word = |i: u32| format!("word {i}");
        assert_eq!(
            run(&frames(512, &word)).expect("at the limit").1.blocks,
            512
        );
        assert!(refused(&frames(513, &word)).contains("more than 512 blocks"));
        let long = refused(&frames(300, &|i| format!("{i:04000}")));
        assert!(long.contains("1 MiB"), "{long}");
        let many = refused(&frames(20_001, &|_| "same".into()));
        assert!(many.contains("1 to 20000 frames"), "{many}");
        assert_eq!(
            run(&frames(20_000, &|_| "same".into()))
                .expect("one block")
                .1
                .blocks,
            1
        );
    }

    #[test]
    fn files_are_bounded_and_bound_to_their_source() {
        let dir = std::env::temp_dir().join(format!("ut link {}", ut_core::JobId::new()));
        std::fs::create_dir_all(&dir).expect("folder");
        let (frames, source) = (dir.join("frames.json"), dir.join("clip.bin"));
        std::fs::write(&frames, packet(&gates(), 0).to_string()).expect("frames");
        std::fs::write(&source, SOURCE).expect("source");
        let (track, report) = link_file(&frames, &source).expect("link");
        assert_eq!((track.blocks.len(), report.occurrences), (5, 3));
        assert_eq!(track.source_sha256, ut_core::sha256_bytes(SOURCE));
        std::fs::write(&source, b"another clip").expect("source");
        let changed = link_file(&frames, &source)
            .err()
            .expect("changed")
            .to_string();
        assert!(changed.contains("original media"), "{changed}");
        assert!(link_file(&frames, &dir.join("missing")).is_err());
        assert!(link_file(&dir.join("missing"), &source).is_err());
        std::fs::write(&frames, vec![b' '; MAX_FRAMES_BYTES + 1]).expect("large");
        let large = link_file(&frames, &source)
            .err()
            .expect("large")
            .to_string();
        assert!(large.contains("under 8 MiB"), "{large}");
        std::fs::remove_dir_all(&dir).expect("clean");
    }
}
