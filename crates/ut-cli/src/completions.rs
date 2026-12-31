use ut_core::{UtError, UtResult};

/// Generate dependency-free native shell completion scripts for `translator`.
pub fn generate_completion_script(shell: &str) -> UtResult<String> {
    match shell.to_ascii_lowercase().as_str() {
        "bash" => Ok(BASH_COMPLETION.to_string()),
        "zsh" => Ok(ZSH_COMPLETION.to_string()),
        "fish" => Ok(FISH_COMPLETION.to_string()),
        "powershell" | "pwsh" => Ok(PWSH_COMPLETION.to_string()),
        other => Err(UtError::Usage(format!(
            "Unsupported shell '{other}' (expected bash|zsh|fish|powershell)"
        ))),
    }
}

const BASH_COMPLETION: &str = r#"_translator_completions() {
    local cur prev words cword
    cur="${COMP_WORDS[COMP_CWORD]}"
    prev="${COMP_WORDS[COMP_CWORD-1]}"
    local cmds="doctor inspect pdf conllu tei jsonl detect frame langpack morphology audio discover decipher translate batch text comedy joke tutor transcribe jobs tm models glossary preset review eval agent tui mcp-serve serve manifest first-contact explore replay live-captions fixtures completions version help"
    if [[ ${COMP_CWORD} -eq 1 ]]; then
        COMPREPLY=( $(compgen -W "${cmds}" -- "${cur}") )
        return 0
    fi
    case "${COMP_WORDS[1]}" in
        pdf) COMPREPLY=( $(compgen -W "extract overlay ocr-track" -- "${cur}") ) ;;
        conllu) COMPREPLY=( $(compgen -W "inspect export" -- "${cur}") ) ;;
        tei) COMPREPLY=( $(compgen -W "extract export" -- "${cur}") ) ;;
        jsonl) COMPREPLY=( $(compgen -W "validate convert" -- "${cur}") ) ;;
        langpack) COMPREPLY=( $(compgen -W "ingest-igt retrieve verify draft" -- "${cur}") ) ;;
        discover) COMPREPLY=( $(compgen -W "text audio visual bench stress-bench" -- "${cur}") ) ;;
        decipher) COMPREPLY=( $(compgen -W "cognates" -- "${cur}") ) ;;
        comedy) COMPREPLY=( $(compgen -W "check diff" -- "${cur}") ) ;;
        jobs) COMPREPLY=( $(compgen -W "list resume retry-save purge" -- "${cur}") ) ;;
        tm) COMPREPLY=( $(compgen -W "import export stats" -- "${cur}") ) ;;
        models) COMPREPLY=( $(compgen -W "list import verify remove" -- "${cur}") ) ;;
        glossary) COMPREPLY=( $(compgen -W "convert import diff" -- "${cur}") ) ;;
        preset) COMPREPLY=( $(compgen -W "init show validate" -- "${cur}") ) ;;
        review) COMPREPLY=( $(compgen -W "check revisions list approve retry polish reject-polish impact export-xliff import-xliff export-doc align" -- "${cur}") ) ;;
        eval) COMPREPLY=( $(compgen -W "run quick index-prompt" -- "${cur}") ) ;;
        serve) COMPREPLY=( $(compgen -W "--self-test --stdio --ipc --backend --ephemeral --loopback --token-env --otel-jsonl --max-requests --workers --max-input-bytes --json" -- "${cur}") ) ;;
        manifest)
            if [[ ${COMP_CWORD} -eq 2 ]]; then
                COMPREPLY=( $(compgen -W "create verify" -- "${cur}") )
            elif [[ "${cur}" == --* ]]; then
                COMPREPLY=( $(compgen -W "--out --manifest --source --model-file --langpack --receipt-file --seed --check-binary --json" -- "${cur}") )
            else
                COMPREPLY=( $(compgen -f -- "${cur}") )
            fi
            ;;
        first-contact) COMPREPLY=( $(compgen -W "init propose observe confirm retract summary interpret compose export contrast benchmark contamination ccg-bench rsa-demo decipher phase2-bench robust-bench heldout-bench" -- "${cur}") ) ;;
        completions) COMPREPLY=( $(compgen -W "bash zsh fish powershell" -- "${cur}") ) ;;
        *)
            if [[ "${cur}" == --* ]]; then
                COMPREPLY=( $(compgen -W "--to --from --out --out-dir --backend --asr --langpack --glossary --preset --formality --format --context --changed-only --collision --project --db --revise-from --subtitle-mode --bilingual --allow-ffmpeg --receipt --recursive --ext --allow-root --verify-models --mark-stale --syntax-compare --playback --preview --confirm-token --confirm-interactive --seeds --known --export-pack --export-artifacts --json --help --version" -- "${cur}") )
            else
                COMPREPLY=( $(compgen -f -- "${cur}") )
            fi
            ;;
    esac
}
complete -F _translator_completions translator
"#;

const ZSH_COMPLETION: &str = r#"#compdef translator
_translator() {
    local -a commands
    commands=(
        'doctor:Inspect local hardware, runtimes, codecs, and CAS model packs'
        'inspect:Inspect document, localization, PDF, or audio file locally'
        'pdf:Extract coordinate-anchored PDF IR or render non-destructive bilingual HTML overlays'
        'conllu:Inspect or export CoNLL-U v2 linguistic treebanks'
        'tei:Extract or export parallel TEI-XML research corpora'
        'jsonl:Validate or convert bilingual JSONL corpora with SHA-256 provenance'
        'detect:Detect dominant language of a file or text string'
        'frame:Analyze semantic frame temporal order and typological underspecification'
        'langpack:Ingest IGT, retrieve MTOB context, verify translations, or compose structural drafts'
        'morphology:Unsupervised MDL morphological segmentation'
        'audio:Extract prosody, discover acoustic motifs, or run speech session bench'
        'discover:Unsupervised text, audio, visual discovery and Solari/Vaelor benchmarks'
        'decipher:Historical cognate and sound-law decipherment'
        'translate:Translate a local document, subtitle, or audio file non-destructively'
        'batch:Batch-translate a directory of local files'
        'text:Translate a text string or stdin locally'
        'transcribe:Transcribe local audio to .ut-transcript.json, SRT, or WebVTT'
        'jobs:List, resume, retry-save, or purge SQLite WAL jobs'
        'tm:Import, export, or inspect project-scoped TMX 1.4b memory'
        'models:List, import, verify, or remove SHA-256 CAS model packs'
        'glossary:Convert, import, or diff CSV/TSV/TBX glossaries'
        'preset:Init, show, or validate portable .ut-preset.json profiles'
        'review:Review, approve, retry, polish, diff impact, or export reviewed documents'
        'eval:Run 7-axis offline evaluation and bootstrap comparison'
        'agent:Run Pi-inspired agentic harness REPL, print mode, or JSON-RPC'
        'tui:Launch split-pane terminal UI with animated state dot and TKG inspector'
        'mcp-serve:Run path-confined, backend-pinned stdio MCP server'
        'serve:Run offline JSON-RPC 2.0 daemon (--self-test, --stdio, --ipc or --loopback)'
        'manifest:Create or verify SHA-256 ut-run-manifest.v1 provenance files'
        'replay:Translate annotated visual or conversation tracks'
        'explore:Inspect source-bound findings and local anchors'
        'first-contact:Interactive BOED/EIG workbench and synthetic proof'
        'fixtures:Generate synthetic Office, subtitle, glossary, and audio fixtures'
        'completions:Generate bash, zsh, fish, or powershell completions'
    )
    _arguments -C '1: :->cmds' '*::arg:->args' \
        '--known[Known comparison lexicon JSON for cognate decipherment]:file:_files' \
        '--export-pack[Export induced LanguagePack JSON file]:file:_files' \
        '--export-artifacts[Export benchmark artifacts directory]:dir:_directories' \
        '--seeds[Number of deterministic benchmark seeds]:count:' \
        '--preview[Preview scoped project deletion without modifying database]' \
        '--confirm-token[Authorize project deletion with scope fingerprint token]:token:' \
        '--confirm-interactive[Confirm project deletion interactively on a TTY]' \
        '--source[Source artifact file to verify against manifest source_sha256]:file:_files' \
        '--check-binary[Verify current translator binary against manifest binary_sha256]' \
        '--playback[Run scripted corrections and guarded playback ledger in live-captions]'
    case "$state" in
        cmds) _describe 'command' commands ;;
        args)
            if [[ "${words[1]}" == "manifest" && $CURRENT -eq 2 ]]; then
                local -a manifest_cmds
                manifest_cmds=('create:Create a ut-run-manifest.v1 file' 'verify:Verify a ut-run-manifest.v1 file offline')
                _describe 'manifest subcommand' manifest_cmds
            else
                _files
            fi
            ;;
    esac
}
_translator "$@"
"#;

const FISH_COMPLETION: &str = r#"complete -c translator -f
for cmd in doctor inspect pdf conllu tei jsonl detect frame langpack morphology audio discover decipher translate batch text comedy joke tutor transcribe jobs tm models glossary preset review eval agent tui mcp-serve serve manifest first-contact explore replay live-captions fixtures completions version help
    complete -c translator -n "__fish_use_subcommand" -a "$cmd"
end
complete -c translator -n "__fish_seen_subcommand_from pdf" -a "extract overlay ocr-track"
complete -c translator -n "__fish_seen_subcommand_from conllu" -a "inspect export"
complete -c translator -n "__fish_seen_subcommand_from tei" -a "extract export"
complete -c translator -n "__fish_seen_subcommand_from jsonl" -a "validate convert"
complete -c translator -n "__fish_seen_subcommand_from langpack" -a "ingest-igt retrieve verify draft"
complete -c translator -n "__fish_seen_subcommand_from discover" -a "text audio visual bench stress-bench"
complete -c translator -n "__fish_seen_subcommand_from decipher" -a "cognates"
complete -c translator -n "__fish_seen_subcommand_from jobs" -a "list resume retry-save purge"
complete -c translator -n "__fish_seen_subcommand_from tm" -a "import export stats"
complete -c translator -n "__fish_seen_subcommand_from models" -a "list import verify remove"
complete -c translator -n "__fish_seen_subcommand_from glossary" -a "convert import diff"
complete -c translator -n "__fish_seen_subcommand_from preset" -a "init show validate"
complete -c translator -n "__fish_seen_subcommand_from review" -a "check revisions list approve retry polish reject-polish impact export-xliff import-xliff export-doc align"
complete -c translator -n "__fish_seen_subcommand_from eval" -a "run quick index-prompt"
complete -c translator -n "__fish_seen_subcommand_from manifest" -a "create verify"
complete -c translator -n "__fish_seen_subcommand_from completions" -a "bash zsh fish powershell"
complete -c translator -l ipc -r -d "Private Unix socket path or Windows pipe name"
complete -c translator -l model-file -r -d "Model artifact for SHA-256"
complete -c translator -l receipt-file -r -d "Receipt artifact for SHA-256"
complete -c translator -l loopback -r -d "Loopback IP:port bind address (127.0.0.1:<port>)"
complete -c translator -l token-env -r -d "Environment variable holding Bearer token for loopback HTTP"
complete -c translator -l otel-jsonl -r -d "Local JSONL file for OpenTelemetry-compatible RPC spans"
complete -c translator -l manifest -r -d "Output path for ut-run-manifest.v1 JSON"
complete -c translator -l source -r -d "Source artifact file for manifest verification"
complete -c translator -l check-binary -d "Verify current translator binary against manifest binary_sha256"
complete -c translator -l playback -d "Run scripted corrections and guarded playback ledger in live-captions"
complete -c translator -l to -d "Target BCP-47 language"
complete -c translator -l from -d "Source language or auto"
complete -c translator -l backend -d "Local backend spec"
complete -c translator -l formality -a "default formal informal polite"
complete -c translator -l preset -r -d "Portable .ut-preset.json file"
complete -c translator -l glossary -r -d "CSV/TSV/TBX glossary file"
complete -c translator -l known -r -d "Known comparison lexicon JSON for cognate decipherment"
complete -c translator -l export-pack -r -d "Export induced LanguagePack JSON"
complete -c translator -l export-artifacts -r -d "Export benchmark artifacts directory"
complete -c translator -l seeds -r -d "Deterministic benchmark seed count"
complete -c translator -l preview -d "Preview scoped project purge without deleting"
complete -c translator -l confirm-token -r -d "Confirm project purge with preview fingerprint token"
complete -c translator -l confirm-interactive -d "Confirm project purge interactively on a TTY"
complete -c translator -l json -d "Machine-readable JSON output"
"#;

const PWSH_COMPLETION: &str = r#"Register-ArgumentCompleter -Native -CommandName translator -ScriptBlock {
    param($wordToComplete, $commandAst, $cursorPosition)
    $cmds = @('doctor','inspect','pdf','conllu','tei','jsonl','detect','frame','langpack','morphology','audio','discover','decipher','translate','batch','text','comedy','joke','tutor','transcribe','jobs','tm','models','glossary','preset','review','eval','agent','tui','mcp-serve','serve','manifest','first-contact','explore','replay','live-captions','fixtures','completions','version','help')
    $tokens = $commandAst.CommandElements | ForEach-Object { $_.Extent.Text }
    if ($tokens.Count -le 2) {
        $cmds | Where-Object { $_ -like "$wordToComplete*" } | ForEach-Object {
            [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_)
        }
        return
    }
    if ($tokens.Count -eq 3 -and $tokens[1] -eq 'manifest' -and -not $wordToComplete.StartsWith('-')) {
        @('create','verify') | Where-Object { $_ -like "$wordToComplete*" } | ForEach-Object {
            [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterValue', $_)
        }
        return
    }
    $flags = @('--to','--from','--out','--out-dir','--backend','--asr','--langpack','--glossary','--preset','--formality','--collision','--project','--db','--revise-from','--subtitle-mode','--bilingual','--allow-ffmpeg','--receipt','--recursive','--ext','--allow-root','--verify-models','--mark-stale','--syntax-compare','--playback','--seeds','--known','--export-pack','--export-artifacts','--preview','--confirm-token','--confirm-interactive','--self-test','--stdio','--ipc','--ephemeral','--source','--model-file','--receipt-file','--check-binary','--loopback','--token-env','--otel-jsonl','--max-requests','--workers','--max-input-bytes','--manifest','--seed','--json','--help','--version')
    $flags | Where-Object { $_ -like "$wordToComplete*" } | ForEach-Object {
        [System.Management.Automation.CompletionResult]::new($_, $_, 'ParameterName', $_)
    }
}
"#;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_all_four_shell_completions_covering_subcommands() {
        for sh in ["bash", "zsh", "fish", "powershell"] {
            let script = generate_completion_script(sh).expect("gen");
            for sub in [
                "doctor",
                "pdf",
                "conllu",
                "tei",
                "jsonl",
                "langpack",
                "discover",
                "decipher",
                "preset",
                "review",
                "mcp-serve",
                "serve",
                "manifest",
                "verify",
                "first-contact",
                "completions",
            ] {
                assert!(script.contains(sub), "{sh} missing subcommand {sub}");
            }
            for flag in [
                "preview",
                "confirm-token",
                "confirm-interactive",
                "known",
                "export-pack",
                "export-artifacts",
                "seeds",
                "source",
                "check-binary",
                "playback",
            ] {
                let needle = if sh == "fish" {
                    format!("-l {flag}")
                } else {
                    format!("--{flag}")
                };
                assert!(script.contains(&needle), "{sh} missing flag {needle}");
            }
        }
        assert!(generate_completion_script("tcsh").is_err());
    }
}
