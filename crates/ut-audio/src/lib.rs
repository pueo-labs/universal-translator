pub mod acoustic_units;
pub mod asr;
pub mod ingest;
pub mod motif_dtw;
pub mod prosody;
pub mod subtitles;
pub mod vad;

pub use acoustic_units::{
    AcousticDiscoveryReport, AcousticUnitConfig, ClusterPurityReport, DiscoveredWord, PhoneSegment,
    SpokenLexiconReport, SynthesisConfig, SynthesizedUtterance, UnitToken, UtteranceTranscript,
    WordOccurrence, discover_acoustic_units, discover_spoken_lexicon, evaluate_cluster_purity,
    evaluate_lexicon_cluster_purity, resample_16k, synthesize_phoneme_sequence,
};
pub use asr::{
    AsrBackend, AsrSegment, AsrWord, DiarizationSpan, FakeAsrBackend, Transcript, TranscriptUnit,
    UnitAlternative, WhisperCppCliBackend, assign_speakers_by_word_overlap,
    transcribe_pcm_with_guardrails,
};
pub use ingest::{
    DecodedAudio, decode_audio_file, decode_audio_via_ffmpeg, resample_mono_16k, write_wav_16k_mono,
};
pub use motif_dtw::{
    DtwResult, MelFrame, MotifCluster, MotifConfig, MotifInstance, discover_acoustic_motifs,
    discover_acoustic_motifs_with_config, extract_log_mel_frames, sakoe_chiba_dtw,
};
pub use prosody::{
    FocusSpan, PauseInterval, PitchFrame, ProsodicTag, ProsodyConfig, ProsodyReport,
    SyllableNucleus, annotate_timed_tokens, extract_prosody, extract_prosody_with_config,
};
pub use subtitles::{
    SubtitleCue, SubtitleFormat, SubtitleMode, SubtitleProfile, compute_suber,
    emit_bilingual_subtitles, emit_srt, emit_webvtt, merge_cues_to_turns, parse_srt, parse_webvtt,
    resegment_utterances_to_cues, validate_subtitle_cues,
};
pub use vad::{EnergySpectralVad, VadConfig, VadEngine, VadSpan, VadSpanKind};
