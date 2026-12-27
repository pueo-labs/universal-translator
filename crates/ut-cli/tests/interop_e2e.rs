//! End-to-end tests for linguistic interop (CoNLL-U / TEI / JSONL), driving both the
//! `ut_formats::linguistic_interop` library and the standalone `interop_cmd` handlers (compiled
//! straight from source so no `main.rs` wiring is required).

#[path = "../src/interop_cmd.rs"]
mod interop_cmd;

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use serde_json::Value;
use ut_formats::linguistic_interop::{
    BilingualRecord, ConlluLimits, JsonlLimits, TeiLimits, extract_tei_segments, format_conllu,
    parse_conllu, read_bilingual_jsonl, source_sha256_of, write_bilingual_jsonl,
    write_bilingual_tei,
};

const CONLLU: &str = "# sent_id = fr-1\n# text = Il va au parc.\n1\tIl\til\tPRON\t_\tPerson=3\t2\tnsubj\t_\t_\n2\tva\taller\tVERB\t_\t_\t0\troot\t_\t_\n3-4\tau\t_\t_\t_\t_\t_\t_\t_\t_\n3\tà\tà\tADP\t_\t_\t5\tcase\t_\t_\n4\tle\tle\tDET\t_\tDefinite=Def\t5\tdet\t_\t_\n4.1\tghost\tghost\tX\t_\t_\t_\t_\t_\t_\n5\tparc\tparc\tNOUN\t_\t_\t2\tobl\t_\tSpaceAfter=No\n6\t.\t.\tPUNCT\t_\t_\t2\tpunct\t_\tSpaceAfter=No\n\n";

struct TempDir(PathBuf);

impl TempDir {
    fn new(tag: &str) -> Self {
        static N: AtomicU32 = AtomicU32::new(0);
        let dir = std::env::temp_dir().join(format!(
            "ut-interop-{tag}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::SeqCst)
        ));
        fs::create_dir_all(&dir).expect("create temp dir");
        Self(dir)
    }

    fn path(&self, name: &str) -> String {
        self.0.join(name).to_string_lossy().into_owned()
    }

    fn write(&self, name: &str, content: &str) -> String {
        let p = self.path(name);
        fs::write(&p, content).expect("write fixture");
        p
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn args(items: &[&str]) -> Vec<String> {
    items.iter().map(ToString::to_string).collect()
}

fn json_of(out: &interop_cmd::InteropOutput) -> Value {
    serde_json::from_str(&out.stdout).expect("valid json output")
}

fn pair(id: &str, s: &str, t: &str) -> BilingualRecord {
    BilingualRecord::new(id, "fr", "en", s, t, source_sha256_of(CONLLU.as_bytes()))
}

// ---- library level --------------------------------------------------------------------------

#[test]
fn library_conllu_round_trip_and_text() {
    let doc = parse_conllu(CONLLU, &ConlluLimits::default()).expect("parse");
    assert_eq!(format_conllu(&doc), CONLLU);
    assert_eq!(doc.to_plain_text(), "Il va au parc.\n");
    let st = doc.stats();
    assert_eq!((st.words, st.multiword_tokens, st.empty_nodes), (6, 1, 1));
}

#[test]
fn library_jsonl_to_tei_and_back_preserves_provenance() {
    let recs = vec![pair("a", "Bonjour & <bienvenue>", "Hello & <welcome>")];
    let jsonl = write_bilingual_jsonl(&recs).expect("jsonl");
    let report = read_bilingual_jsonl(&jsonl, &JsonlLimits::default()).expect("read");
    assert_eq!(report.records, recs);
    let xml = write_bilingual_tei(&report.records, "Corpus").expect("tei");
    assert!(xml.contains(&recs[0].source_sha256));
    let ex = extract_tei_segments(&xml, &TeiLimits::default()).expect("extract");
    assert_eq!(ex.segments[0].text, "Bonjour & <bienvenue>");
    assert_eq!(ex.segments[1].text, "Hello & <welcome>");
}

#[test]
fn library_tei_rejects_external_entities() {
    let xxe = "<!DOCTYPE TEI [<!ENTITY e SYSTEM \"http://127.0.0.1:1/x\">]><TEI><p>&e;</p></TEI>";
    assert!(extract_tei_segments(xxe, &TeiLimits::default()).is_err());
}

// ---- command handlers -----------------------------------------------------------------------

#[test]
fn cmd_conllu_inspect_json_and_text() {
    let dir = TempDir::new("conllu-inspect");
    let file = dir.write("in.conllu", CONLLU);
    let out = interop_cmd::run_conllu(&args(&["inspect", &file, "--json"]), true).expect("inspect");
    assert!(out.success);
    let v = json_of(&out);
    assert_eq!(v["valid"], true);
    assert_eq!(v["stats"]["words"], 6);
    assert_eq!(v["stats"]["multiword_tokens"], 1);
    assert_eq!(v["stats"]["empty_nodes"], 1);
    assert_eq!(v["sentences"][0]["sent_id"], "fr-1");
    assert_eq!(v["source_sha256"], source_sha256_of(CONLLU.as_bytes()));

    let plain = interop_cmd::run_conllu(&args(&["inspect", &file]), false).expect("inspect");
    assert!(plain.stdout.contains("sentences: 1"), "{}", plain.stdout);
}

#[test]
fn cmd_conllu_export_formats_and_out_collision() {
    let dir = TempDir::new("conllu-export");
    let file = dir.write("in.conllu", CONLLU);

    let text = interop_cmd::run_conllu(&args(&["export", &file, "--format", "text"]), false)
        .expect("text");
    assert_eq!(text.stdout, "Il va au parc.\n");

    let igt =
        interop_cmd::run_conllu(&args(&["export", &file, "--format", "igt"]), false).expect("igt");
    assert!(
        igt.stdout.starts_with("# fr-1\nIl")
            && igt.stdout.contains("aller")
            && igt.stdout.contains("à+le")
            && igt.stdout.contains("ADP+Definite=Def"),
        "{}",
        igt.stdout
    );

    let canonical = dir.path("canon.conllu");
    let wrote = interop_cmd::run_conllu(
        &args(&[
            "export", &file, "--format", "conllu", "--out", &canonical, "--json",
        ]),
        true,
    )
    .expect("conllu");
    let v = json_of(&wrote);
    assert_eq!(v["output"]["bytes"], CONLLU.len());
    assert_eq!(fs::read_to_string(&canonical).expect("read"), CONLLU);

    // Never overwrite.
    let err = interop_cmd::run_conllu(
        &args(&["export", &file, "--format", "conllu", "--out", &canonical]),
        false,
    )
    .expect_err("collision");
    assert!(err.to_string().contains("output collision"), "{err}");
}

#[test]
fn cmd_conllu_rejects_bad_input_and_oversize() {
    let dir = TempDir::new("conllu-bad");
    let bad = dir.write("bad.conllu", "1\tonly\tthree\n");
    let err = interop_cmd::run_conllu(&args(&["inspect", &bad]), false).expect_err("bad");
    assert!(err.to_string().contains("CONLLU_MALFORMED"), "{err}");

    let file = dir.write("ok.conllu", CONLLU);
    let err = interop_cmd::run_conllu(&args(&["inspect", &file, "--max-bytes", "16"]), false)
        .expect_err("oversize");
    assert!(err.to_string().contains("INPUT_FILE_TOO_LARGE"), "{err}");

    assert!(interop_cmd::run_conllu(&args(&["inspect", &file, "--bogus", "1"]), false).is_err());
    assert!(interop_cmd::run_conllu(&args(&["export", &file]), false).is_err());
    assert!(
        interop_cmd::run_conllu(&args(&["inspect", "/definitely/missing.conllu"]), false).is_err()
    );
    assert!(interop_cmd::run_conllu(&args(&[]), false).is_err());
}

#[test]
fn cmd_jsonl_validate_reports_malformed_lines() {
    let dir = TempDir::new("jsonl-validate");
    let good = write_bilingual_jsonl(&[pair("a", "x", "y"), pair("b", "p", "q")]).expect("jsonl");
    let ok_file = dir.write("good.jsonl", &good);
    let out = interop_cmd::run_jsonl(&args(&["validate", &ok_file, "--json"]), true).expect("v");
    assert!(out.success);
    let v = json_of(&out);
    assert_eq!(v["valid"], true);
    assert_eq!(v["records"], 2);
    assert_eq!(v["source_sha256"], source_sha256_of(good.as_bytes()));

    let bad_file = dir.write("bad.jsonl", &format!("{good}garbage\n{{\"id\":1}}\n"));
    let out = interop_cmd::run_jsonl(&args(&["validate", &bad_file, "--json"]), true).expect("v");
    assert!(!out.success);
    let v = json_of(&out);
    assert_eq!(v["valid"], false);
    assert_eq!(v["issues"].as_array().map(Vec::len), Some(2));
    assert_eq!(v["issues"][0]["line"], 3);

    // The malformed-line bound refuses the read outright.
    let err = interop_cmd::run_jsonl(
        &args(&["validate", &bad_file, "--max-malformed", "1"]),
        false,
    )
    .expect_err("bounded");
    assert!(
        err.to_string().contains("JSONL_TOO_MANY_MALFORMED"),
        "{err}"
    );
}

#[test]
fn cmd_jsonl_convert_to_tei_then_tei_extract_round_trip() {
    let dir = TempDir::new("jsonl-tei");
    let jsonl = write_bilingual_jsonl(&[pair("a", "Salut", "Hi"), pair("b", "Chat", "Cat")])
        .expect("jsonl");
    let src = dir.write("pairs.jsonl", &jsonl);
    let xml_path = dir.path("pairs.xml");
    let out = interop_cmd::run_jsonl(
        &args(&[
            "convert",
            &src,
            "--to",
            "tei",
            "--title",
            "My <corpus>",
            "--out",
            &xml_path,
            "--json",
        ]),
        true,
    )
    .expect("convert");
    let v = json_of(&out);
    assert_eq!(v["records"], 2);
    let xml = fs::read_to_string(&xml_path).expect("xml");
    assert!(xml.contains("My &lt;corpus&gt;"));

    let extracted =
        interop_cmd::run_tei(&args(&["extract", &xml_path, "--json"]), true).expect("extract");
    let v = json_of(&extracted);
    assert_eq!(v["segment_count"], 4);
    assert_eq!(v["title"], "My <corpus>");
    assert_eq!(v["segments"][0]["text"], "Salut");
    assert_eq!(v["segments"][1]["lang"], "en");

    // canonical jsonl -> jsonl is idempotent
    let again =
        interop_cmd::run_jsonl(&args(&["convert", &src, "--to", "jsonl"]), false).expect("jsonl");
    assert_eq!(again.stdout, jsonl);
}

#[test]
fn cmd_tei_export_and_refusals() {
    let dir = TempDir::new("tei-export");
    let jsonl = write_bilingual_jsonl(&[pair("a", "Un", "One")]).expect("jsonl");
    let src = dir.write("p.jsonl", &jsonl);
    let out_path = dir.path("p.xml");
    let out =
        interop_cmd::run_tei(&args(&["export", &src, "--out", &out_path]), false).expect("export");
    assert!(out.stdout.contains("wrote tei-xml"), "{}", out.stdout);
    assert!(Path::new(&out_path).is_file());
    assert!(interop_cmd::run_tei(&args(&["export", &src]), false).is_err());
    assert!(interop_cmd::run_tei(&args(&["export", &src, "--out", &out_path]), false).is_err());

    // Strict conversion: any malformed line refuses the export.
    let bad = dir.write("bad.jsonl", &format!("{jsonl}nope\n"));
    let out2 = dir.path("never.xml");
    assert!(interop_cmd::run_tei(&args(&["export", &bad, "--out", &out2]), false).is_err());
    assert!(!Path::new(&out2).exists());

    // XXE document is refused by the handler.
    let xxe = dir.write(
        "xxe.xml",
        "<?xml version=\"1.0\"?><!DOCTYPE TEI [<!ENTITY x SYSTEM \"file:///etc/passwd\">]><TEI><p>&x;</p></TEI>",
    );
    let err = interop_cmd::run_tei(&args(&["extract", &xxe]), false).expect_err("xxe");
    assert!(err.to_string().contains("TEI_DTD_REFUSED"), "{err}");
}

#[test]
fn cmd_tei_extract_text_mode_is_tsv() {
    let dir = TempDir::new("tei-tsv");
    let tei = dir.write(
        "t.xml",
        "<TEI xmlns=\"http://www.tei-c.org/ns/1.0\" xml:lang=\"de\"><text><body><p><s xml:id=\"x1\">Hallo\tWelt</s></p></body></text></TEI>",
    );
    let out = interop_cmd::run_tei(&args(&["extract", &tei]), false).expect("extract");
    assert_eq!(out.stdout, "x1\tde\tHallo Welt\n");
}

#[test]
fn cmd_finish_wrappers_report_validation_failure() {
    let dir = TempDir::new("finish");
    let bad = dir.write("bad.jsonl", "not json\n");
    let err = interop_cmd::cmd_jsonl(&args(&["validate", &bad]), false).expect_err("invalid");
    assert!(
        err.to_string().contains("INTEROP_VALIDATION_FAILED"),
        "{err}"
    );
    let good = dir.write("ok.conllu", CONLLU);
    interop_cmd::cmd_conllu(&args(&["inspect", &good]), false).expect("ok");
    let xml = dir.write("t.xml", "<TEI><p>hi</p></TEI>");
    interop_cmd::cmd_tei(&args(&["extract", &xml]), false).expect("ok");
}
