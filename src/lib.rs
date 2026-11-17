use nih_plug::prelude::*;
use nih_plug_egui::egui::Color32;
use nih_plug_egui::{create_egui_editor, egui, EguiState};
use std::f32::consts::PI;
use std::sync::Arc;

mod color;
mod extra;
mod fx;

const MAX_DELAY_SECONDS: f32 = 2.0;
/// History length for the granulizer and beat repeater (covers 1/4 note down to 30 BPM).
const MAX_HISTORY_SECONDS: f32 = 2.0;
const BYPASS_FADE_MS: f32 = 10.0;
const REPEAT_FADE_MS: f32 = 4.0;

/// Serial chain: Amp -> Tube -> Dual Triode -> Drive -> Comp -> Tape -> Clipper -> Filter ->
/// Granulizer -> Beat Repeat -> Reverser -> Doubler -> Slap -> Delay -> Gated Reverb -> Shimmer ->
/// Chorus -> Flanger -> Phaser -> Bitcrusher -> Widener -> Tape Stop -> Output.
pub struct MultiFxRack {
    params: Arc<RackParams>,
    sample_rate: f32,
    svf: [Svf; 2],
    delay_buf: [Vec<f32>; 2],
    write_pos: usize,
    granulizer: fx::Granulizer,
    repeater: fx::Repeater,
    reverser: extra::Reverser,
    shimmer: fx::Shimmer,
    color: color::ColorChain,
    doubler: fx::Doubler,
    slap: fx::Slap,
    gated: fx::GatedReverb,
    chorus: extra::Chorus,
    flanger: extra::Flanger,
    phaser: extra::Phaser,
    crush: extra::Bitcrusher,
    widener: extra::Widener,
    tapestop: extra::TapeStop,
    shelf_eq: extra::ShelfEq,
    ramps: Ramps,
    amp_gain: GainCache,
    tube_gain: GainCache,
    triode_gain: GainCache,
    tape_gain: GainCache,
    gated_gain: GainCache,
}

#[derive(Clone, Copy)]
struct GainCache {
    db: f32,
    gain: f32,
}

impl GainCache {
    const fn new() -> Self {
        Self {
            db: f32::NAN,
            gain: 0.0,
        }
    }

    #[inline]
    fn get(&mut self, db: f32) -> f32 {
        if db != self.db {
            self.db = db;
            self.gain = db_to_gain(db);
        }
        self.gain
    }
}

/// One bypass fade per module; the color chain keeps its own.
struct Ramps {
    doubler: fx::Ramp,
    slap: fx::Ramp,
    gated: fx::Ramp,
    filter: fx::Ramp,
    grain: fx::Ramp,
    repeat: fx::Ramp,
    reverse: fx::Ramp,
    delay: fx::Ramp,
    shimmer: fx::Ramp,
    chorus: fx::Ramp,
    flanger: fx::Ramp,
    phaser: fx::Ramp,
    crush: fx::Ramp,
    widen: fx::Ramp,
}

impl Ramps {
    fn new(sr: f32) -> Self {
        let r = || fx::Ramp::new(sr, BYPASS_FADE_MS);
        Self {
            doubler: r(),
            slap: r(),
            gated: r(),
            filter: r(),
            grain: r(),
            repeat: r(),
            reverse: r(),
            delay: r(),
            shimmer: r(),
            chorus: r(),
            flanger: r(),
            phaser: r(),
            crush: r(),
            widen: r(),
        }
    }
}

#[derive(Params)]
pub struct RackParams {
    #[persist = "editor-state-v5"]
    editor_state: Arc<EguiState>,
    #[nested(group = "Amp")]
    amp: AmpParams,
    #[nested(group = "Tube")]
    tube: TubeParams,
    #[nested(group = "Dual Triode")]
    triode: TriodeParams,
    #[nested(group = "Drive")]
    drive: DriveParams,
    #[nested(group = "Compressor")]
    comp: CompParams,
    #[nested(group = "Tape")]
    tape: TapeParams,
    #[nested(group = "Clipper")]
    clipper: ClipperParams,
    #[nested(group = "Filter")]
    filter: FilterParams,
    #[nested(group = "Granulizer")]
    grain: GrainParams,
    #[nested(group = "Beat Repeat")]
    repeat: RepeatParams,
    #[nested(group = "Reverser")]
    reverse: ReverseParams,
    #[nested(group = "Doubler")]
    doubler: DoublerParams,
    #[nested(group = "Slap Delay")]
    slap: SlapParams,
    #[nested(group = "Delay")]
    delay: DelayParams,
    #[nested(group = "Gated Reverb")]
    gated: GatedParams,
    #[nested(group = "Shimmer")]
    shimmer: ShimmerParams,
    #[nested(group = "Chorus")]
    chorus: ChorusParams,
    #[nested(group = "Flanger")]
    flanger: FlangerParams,
    #[nested(group = "Phaser")]
    phaser: PhaserParams,
    #[nested(group = "Bitcrusher")]
    crush: CrushParams,
    #[nested(group = "Widener")]
    widener: WidenerParams,
    #[nested(group = "Tape Stop")]
    tapestop: TapeStopParams,
    #[id = "out"]
    output: FloatParam,
    /// OUTPUT: macro dry/wet for every module in a card color group
    #[id = "grp_tone"]
    group_tone: FloatParam,
    #[id = "grp_sat"]
    group_sat: FloatParam,
    #[id = "grp_dyn"]
    group_dyn: FloatParam,
    #[id = "grp_time"]
    group_time: FloatParam,
    /// OUTPUT: shelf EQ on the rack's output
    #[id = "eq_low"]
    eq_low: FloatParam,
    #[id = "eq_low_hz"]
    eq_low_hz: FloatParam,
    #[id = "eq_high"]
    eq_high: FloatParam,
    #[id = "eq_high_hz"]
    eq_high_hz: FloatParam,
    /// RANDOM: how far each knob moves toward its random value
    #[id = "rnd_amt"]
    random_amount: FloatParam,
    /// RANDOM: how widely random values spread around the middle of each knob's range
    #[id = "rnd_range"]
    random_range: FloatParam,
    /// RANDOM: the chance each knob changes at all
    #[id = "rnd_chance"]
    random_chance: FloatParam,
    /// RANDOM: the chance each module's on/off state flips
    #[id = "rnd_mods"]
    random_mods: FloatParam,
}

#[derive(Params)]
struct DriveParams {
    #[id = "drive_on"]
    on: BoolParam,
    #[id = "drive"]
    amount: FloatParam,
}

#[derive(Params)]
struct FilterParams {
    #[id = "flt_on"]
    on: BoolParam,
    #[id = "cutoff"]
    cutoff: FloatParam,
    #[id = "res"]
    resonance: FloatParam,
}

#[derive(Params)]
struct DelayParams {
    #[id = "dly_on"]
    on: BoolParam,
    #[id = "dly_time"]
    time: FloatParam,
    #[id = "dly_fb"]
    feedback: FloatParam,
    #[id = "dly_mix"]
    mix: FloatParam,
}

#[derive(Params)]
struct ClipperParams {
    #[id = "clip_on"]
    on: BoolParam,
    #[id = "clip_ceil"]
    ceiling: FloatParam,
}

#[derive(Params)]
struct GrainParams {
    #[id = "grn_on"]
    on: BoolParam,
    #[id = "grn_size"]
    size: FloatParam,
    #[id = "grn_density"]
    density: FloatParam,
    #[id = "grn_spray"]
    spray: FloatParam,
    #[id = "grn_pitch"]
    pitch: FloatParam,
    #[id = "grn_mix"]
    mix: FloatParam,
}

#[derive(Enum, PartialEq, Clone, Copy)]
enum Division {
    #[id = "4"]
    #[name = "1/4"]
    Quarter,
    #[id = "8"]
    #[name = "1/8"]
    Eighth,
    #[id = "16"]
    #[name = "1/16"]
    Sixteenth,
    #[id = "32"]
    #[name = "1/32"]
    ThirtySecond,
}

impl Division {
    fn beats(self) -> f32 {
        match self {
            Division::Quarter => 1.0,
            Division::Eighth => 0.5,
            Division::Sixteenth => 0.25,
            Division::ThirtySecond => 0.125,
        }
    }
}

#[derive(Params)]
struct RepeatParams {
    #[id = "rpt_on"]
    on: BoolParam,
    #[id = "rpt_div"]
    division: EnumParam<Division>,
    #[id = "rpt_mix"]
    mix: FloatParam,
}

#[derive(Params)]
struct ReverseParams {
    #[id = "rev_on"]
    on: BoolParam,
    #[id = "rev_size"]
    size: FloatParam,
    #[id = "rev_mix"]
    mix: FloatParam,
}

#[derive(Params)]
struct ShimmerParams {
    #[id = "shm_on"]
    on: BoolParam,
    #[id = "shm_decay"]
    decay: FloatParam,
    #[id = "shm_amount"]
    amount: FloatParam,
    #[id = "shm_mix"]
    mix: FloatParam,
}

#[derive(Params)]
struct AmpParams {
    #[id = "amp_on"]
    on: BoolParam,
    #[id = "amp_gain"]
    gain: FloatParam,
    #[id = "amp_bass"]
    bass: FloatParam,
    #[id = "amp_mid"]
    mid: FloatParam,
    #[id = "amp_treble"]
    treble: FloatParam,
    #[id = "amp_level"]
    level: FloatParam,
}

#[derive(Params)]
struct TubeParams {
    #[id = "tube_on"]
    on: BoolParam,
    #[id = "tube_drive"]
    drive: FloatParam,
    #[id = "tube_bias"]
    bias: FloatParam,
    #[id = "tube_mix"]
    mix: FloatParam,
}

#[derive(Params)]
struct TriodeParams {
    #[id = "tri_on"]
    on: BoolParam,
    #[id = "tri_drive"]
    drive: FloatParam,
    #[id = "tri_bias"]
    bias: FloatParam,
    #[id = "tri_tone"]
    tone: FloatParam,
}

#[derive(Params)]
struct CompParams {
    #[id = "comp_on"]
    on: BoolParam,
    #[id = "comp_thr"]
    threshold: FloatParam,
    #[id = "comp_ratio"]
    ratio: FloatParam,
    #[id = "comp_atk"]
    attack: FloatParam,
    #[id = "comp_rel"]
    release: FloatParam,
    #[id = "comp_makeup"]
    makeup: FloatParam,
}

#[derive(Params)]
struct TapeParams {
    #[id = "tape_on"]
    on: BoolParam,
    #[id = "tape_drive"]
    drive: FloatParam,
    #[id = "tape_squash"]
    squash: FloatParam,
    #[id = "tape_age"]
    age: FloatParam,
    #[id = "tape_mix"]
    mix: FloatParam,
}

#[derive(Params)]
struct DoublerParams {
    #[id = "dbl_on"]
    on: BoolParam,
    #[id = "dbl_time"]
    time: FloatParam,
    #[id = "dbl_depth"]
    depth: FloatParam,
    #[id = "dbl_width"]
    width: FloatParam,
    #[id = "dbl_mix"]
    mix: FloatParam,
}

#[derive(Params)]
struct SlapParams {
    #[id = "slap_on"]
    on: BoolParam,
    #[id = "slap_time"]
    time: FloatParam,
    #[id = "slap_fb"]
    feedback: FloatParam,
    #[id = "slap_tone"]
    tone: FloatParam,
    #[id = "slap_mix"]
    mix: FloatParam,
}

#[derive(Params)]
struct GatedParams {
    #[id = "gate_on"]
    on: BoolParam,
    #[id = "gate_size"]
    size: FloatParam,
    #[id = "gate_thr"]
    threshold: FloatParam,
    #[id = "gate_hold"]
    hold: FloatParam,
    #[id = "gate_mix"]
    mix: FloatParam,
}

#[derive(Params)]
struct ChorusParams {
    #[id = "cho_on"]
    on: BoolParam,
    #[id = "cho_rate"]
    rate: FloatParam,
    #[id = "cho_depth"]
    depth: FloatParam,
    #[id = "cho_mix"]
    mix: FloatParam,
}

#[derive(Params)]
struct FlangerParams {
    #[id = "fla_on"]
    on: BoolParam,
    #[id = "fla_rate"]
    rate: FloatParam,
    #[id = "fla_depth"]
    depth: FloatParam,
    #[id = "fla_fb"]
    feedback: FloatParam,
    #[id = "fla_mix"]
    mix: FloatParam,
}

#[derive(Params)]
struct PhaserParams {
    #[id = "phs_on"]
    on: BoolParam,
    #[id = "phs_rate"]
    rate: FloatParam,
    #[id = "phs_depth"]
    depth: FloatParam,
    #[id = "phs_fb"]
    feedback: FloatParam,
    #[id = "phs_mix"]
    mix: FloatParam,
}

#[derive(Params)]
struct CrushParams {
    #[id = "crush_on"]
    on: BoolParam,
    #[id = "crush_bits"]
    bits: IntParam,
    #[id = "crush_down"]
    down: IntParam,
    #[id = "crush_mix"]
    mix: FloatParam,
}

#[derive(Params)]
struct TapeStopParams {
    // On engages the stop; bypassing it lets playback spin back up to live
    #[id = "tstop_on"]
    on: BoolParam,
    #[id = "tstop_stop"]
    stop: FloatParam,
    #[id = "tstop_start"]
    start: FloatParam,
}

#[derive(Params)]
struct WidenerParams {
    #[id = "wid_on"]
    on: BoolParam,
    #[id = "wid_width"]
    width: FloatParam,
}

/// Plain-dB parameter (for thresholds and tone EQ, where the dB value itself is used).
fn db_param(name: &str, default: f32, min: f32, max: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min, max })
        .with_smoother(SmoothingStyle::Linear(20.0))
        .with_unit(" dB")
        .with_value_to_string(formatters::v2s_f32_rounded(1))
}

fn ms_param(name: &str, default: f32, min: f32, max: f32) -> FloatParam {
    FloatParam::new(
        name,
        default,
        FloatRange::Skewed {
            min,
            max,
            factor: FloatRange::skew_factor(-1.0),
        },
    )
    .with_smoother(SmoothingStyle::Linear(50.0))
    .with_unit(" ms")
    .with_value_to_string(formatters::v2s_f32_rounded(1))
}

fn hz_param(name: &str, default: f32, min: f32, max: f32) -> FloatParam {
    FloatParam::new(
        name,
        default,
        FloatRange::Skewed {
            min,
            max,
            factor: FloatRange::skew_factor(-1.0),
        },
    )
    .with_smoother(SmoothingStyle::Logarithmic(20.0))
    .with_value_to_string(formatters::v2s_f32_hz_then_khz(1))
    .with_string_to_value(formatters::s2v_f32_hz_then_khz())
}

fn percent_param(name: &str, default: f32) -> FloatParam {
    FloatParam::new(name, default, FloatRange::Linear { min: 0.0, max: 1.0 })
        .with_smoother(SmoothingStyle::Linear(20.0))
        .with_unit(" %")
        .with_value_to_string(formatters::v2s_f32_percentage(0))
        .with_string_to_value(formatters::s2v_f32_percentage())
}

fn gain_param(name: &str, min_db: f32, max_db: f32) -> FloatParam {
    FloatParam::new(
        name,
        util::db_to_gain(0.0),
        FloatRange::Skewed {
            min: util::db_to_gain(min_db),
            max: util::db_to_gain(max_db),
            factor: FloatRange::gain_skew_factor(min_db, max_db),
        },
    )
    .with_smoother(SmoothingStyle::Logarithmic(50.0))
    .with_unit(" dB")
    .with_value_to_string(formatters::v2s_f32_gain_to_db(1))
    .with_string_to_value(formatters::s2v_f32_gain_to_db())
}

impl Default for RackParams {
    fn default() -> Self {
        Self {
            editor_state: EguiState::from_size(1436, 700),
            amp: AmpParams {
                on: BoolParam::new("Amp On", false),
                gain: db_param("Gain", 18.0, 0.0, 40.0),
                bass: db_param("Bass", 0.0, -12.0, 12.0),
                mid: db_param("Mid", 0.0, -12.0, 12.0),
                treble: db_param("Treble", 0.0, -12.0, 12.0),
                level: gain_param("Level", -30.0, 12.0),
            },
            tube: TubeParams {
                on: BoolParam::new("Tube On", false),
                drive: db_param("Drive", 6.0, 0.0, 24.0),
                bias: FloatParam::new("Bias", 0.25, FloatRange::Linear { min: 0.0, max: 0.6 })
                    .with_smoother(SmoothingStyle::Linear(20.0))
                    .with_value_to_string(formatters::v2s_f32_rounded(2)),
                mix: percent_param("Mix", 1.0),
            },
            triode: TriodeParams {
                on: BoolParam::new("Dual Triode On", false),
                drive: db_param("Drive", 12.0, 0.0, 30.0),
                bias: FloatParam::new("Bias", 0.3, FloatRange::Linear { min: 0.0, max: 0.6 })
                    .with_smoother(SmoothingStyle::Linear(20.0))
                    .with_value_to_string(formatters::v2s_f32_rounded(2)),
                tone: hz_param("Tone", 6000.0, 1000.0, 12_000.0),
            },
            comp: CompParams {
                on: BoolParam::new("Comp On", false),
                threshold: db_param("Threshold", -18.0, -60.0, 0.0),
                ratio: FloatParam::new(
                    "Ratio",
                    4.0,
                    FloatRange::Skewed {
                        min: 1.0,
                        max: 20.0,
                        factor: FloatRange::skew_factor(-1.5),
                    },
                )
                .with_smoother(SmoothingStyle::Linear(20.0))
                .with_value_to_string(formatters::v2s_f32_rounded(1)),
                attack: ms_param("Attack", 10.0, 0.1, 100.0),
                release: ms_param("Release", 120.0, 10.0, 1000.0)
                    .with_value_to_string(formatters::v2s_f32_rounded(0)),
                makeup: db_param("Makeup", 0.0, 0.0, 24.0),
            },
            tape: TapeParams {
                on: BoolParam::new("Tape On", false),
                drive: db_param("Drive", 6.0, 0.0, 24.0),
                squash: percent_param("Squash", 0.4),
                age: percent_param("Age", 0.3),
                mix: percent_param("Mix", 1.0),
            },
            doubler: DoublerParams {
                on: BoolParam::new("Doubler On", false),
                time: ms_param("Time", 18.0, 5.0, 40.0),
                depth: ms_param("Depth", 1.5, 0.1, 5.0),
                width: percent_param("Width", 1.0),
                mix: percent_param("Mix", 0.5),
            },
            slap: SlapParams {
                on: BoolParam::new("Slap On", false),
                time: ms_param("Time", 110.0, 40.0, 200.0),
                feedback: FloatParam::new(
                    "Feedback",
                    0.15,
                    FloatRange::Linear { min: 0.0, max: 0.6 },
                )
                .with_smoother(SmoothingStyle::Linear(20.0))
                .with_unit(" %")
                .with_value_to_string(formatters::v2s_f32_percentage(0))
                .with_string_to_value(formatters::s2v_f32_percentage()),
                tone: hz_param("Tone", 4000.0, 1000.0, 12_000.0),
                mix: percent_param("Mix", 0.35),
            },
            gated: GatedParams {
                on: BoolParam::new("Gated Reverb On", false),
                size: percent_param("Size", 0.9),
                threshold: db_param("Threshold", -30.0, -60.0, 0.0),
                hold: ms_param("Hold", 250.0, 50.0, 800.0),
                mix: percent_param("Mix", 0.5),
            },
            drive: DriveParams {
                on: BoolParam::new("Drive On", false),
                amount: gain_param("Drive", 0.0, 36.0),
            },
            clipper: ClipperParams {
                on: BoolParam::new("Clipper On", false),
                ceiling: gain_param("Ceiling", -24.0, 0.0),
            },
            filter: FilterParams {
                on: BoolParam::new("Filter On", false),
                cutoff: FloatParam::new(
                    "Cutoff",
                    20_000.0,
                    FloatRange::Skewed {
                        min: 20.0,
                        max: 20_000.0,
                        factor: FloatRange::skew_factor(-2.0),
                    },
                )
                .with_smoother(SmoothingStyle::Logarithmic(20.0))
                .with_value_to_string(formatters::v2s_f32_hz_then_khz(1))
                .with_string_to_value(formatters::s2v_f32_hz_then_khz()),
                resonance: FloatParam::new(
                    "Resonance",
                    0.707,
                    FloatRange::Skewed {
                        min: 0.5,
                        max: 10.0,
                        factor: FloatRange::skew_factor(-1.0),
                    },
                )
                .with_smoother(SmoothingStyle::Linear(20.0))
                .with_value_to_string(formatters::v2s_f32_rounded(2)),
            },
            grain: GrainParams {
                on: BoolParam::new("Granulizer On", false),
                // No smoothers on grain shape: each grain latches its values when it spawns
                size: FloatParam::new(
                    "Size",
                    80.0,
                    FloatRange::Skewed {
                        min: 10.0,
                        max: 200.0,
                        factor: FloatRange::skew_factor(-1.0),
                    },
                )
                .with_unit(" ms")
                .with_value_to_string(formatters::v2s_f32_rounded(0)),
                density: FloatParam::new(
                    "Density",
                    15.0,
                    FloatRange::Skewed {
                        min: 1.0,
                        max: 60.0,
                        factor: FloatRange::skew_factor(-1.0),
                    },
                )
                .with_unit(" /s")
                .with_value_to_string(formatters::v2s_f32_rounded(1)),
                spray: FloatParam::new(
                    "Spray",
                    100.0,
                    FloatRange::Linear {
                        min: 0.0,
                        max: 1000.0,
                    },
                )
                .with_unit(" ms")
                .with_value_to_string(formatters::v2s_f32_rounded(0)),
                pitch: FloatParam::new(
                    "Pitch",
                    0.0,
                    FloatRange::Linear {
                        min: -12.0,
                        max: 12.0,
                    },
                )
                .with_step_size(1.0)
                .with_unit(" st")
                // Adding 0.0 turns -0.0 into 0.0 so "-0 st" never shows up (breaks round-trips)
                .with_value_to_string(Arc::new(|v| format!("{:.0}", v + 0.0))),
                mix: percent_param("Mix", 0.5),
            },
            repeat: RepeatParams {
                on: BoolParam::new("Repeat On", false),
                division: EnumParam::new("Division", Division::Sixteenth),
                mix: percent_param("Mix", 1.0),
            },
            reverse: ReverseParams {
                on: BoolParam::new("Reverser On", false),
                size: FloatParam::new(
                    "Size",
                    250.0,
                    FloatRange::Skewed {
                        min: 50.0,
                        max: 1000.0,
                        factor: FloatRange::skew_factor(-1.0),
                    },
                )
                .with_smoother(SmoothingStyle::Linear(50.0))
                .with_unit(" ms")
                .with_value_to_string(formatters::v2s_f32_rounded(0)),
                mix: percent_param("Mix", 1.0),
            },
            delay: DelayParams {
                on: BoolParam::new("Delay On", false),
                // Smoothed with a fractional read, so automation glides like tape instead of clicking
                time: FloatParam::new(
                    "Time",
                    350.0,
                    FloatRange::Skewed {
                        min: 1.0,
                        max: MAX_DELAY_SECONDS * 1000.0,
                        factor: FloatRange::skew_factor(-1.0),
                    },
                )
                .with_smoother(SmoothingStyle::Linear(150.0))
                .with_unit(" ms")
                .with_value_to_string(formatters::v2s_f32_rounded(0)),
                feedback: FloatParam::new(
                    "Feedback",
                    0.35,
                    FloatRange::Linear {
                        min: 0.0,
                        max: 0.95,
                    },
                )
                .with_smoother(SmoothingStyle::Linear(20.0))
                .with_unit(" %")
                .with_value_to_string(formatters::v2s_f32_percentage(0))
                .with_string_to_value(formatters::s2v_f32_percentage()),
                mix: percent_param("Mix", 0.3),
            },
            shimmer: ShimmerParams {
                on: BoolParam::new("Shimmer On", false),
                decay: percent_param("Decay", 0.7),
                amount: percent_param("Shimmer", 0.5),
                mix: percent_param("Mix", 0.35),
            },
            chorus: ChorusParams {
                on: BoolParam::new("Chorus On", false),
                rate: FloatParam::new(
                    "Rate",
                    0.8,
                    FloatRange::Skewed {
                        min: 0.1,
                        max: 8.0,
                        factor: FloatRange::skew_factor(-1.0),
                    },
                )
                .with_smoother(SmoothingStyle::Linear(20.0))
                .with_unit(" Hz")
                .with_value_to_string(formatters::v2s_f32_rounded(1)),
                depth: ms_param("Depth", 3.0, 0.5, 8.0),
                mix: percent_param("Mix", 0.5),
            },
            flanger: FlangerParams {
                on: BoolParam::new("Flanger On", false),
                rate: FloatParam::new(
                    "Rate",
                    0.3,
                    FloatRange::Skewed {
                        min: 0.05,
                        max: 5.0,
                        factor: FloatRange::skew_factor(-1.0),
                    },
                )
                .with_smoother(SmoothingStyle::Linear(20.0))
                .with_unit(" Hz")
                .with_value_to_string(formatters::v2s_f32_rounded(2)),
                depth: percent_param("Depth", 0.7),
                // Capped at +-0.7 to keep the comb's resonance peak near 3x
                feedback: FloatParam::new(
                    "Feedback",
                    0.5,
                    FloatRange::Linear {
                        min: -0.7,
                        max: 0.7,
                    },
                )
                .with_smoother(SmoothingStyle::Linear(20.0))
                .with_unit(" %")
                .with_value_to_string(formatters::v2s_f32_percentage(0))
                .with_string_to_value(formatters::s2v_f32_percentage()),
                mix: percent_param("Mix", 0.5),
            },
            phaser: PhaserParams {
                on: BoolParam::new("Phaser On", false),
                rate: FloatParam::new(
                    "Rate",
                    0.4,
                    FloatRange::Skewed {
                        min: 0.05,
                        max: 5.0,
                        factor: FloatRange::skew_factor(-1.0),
                    },
                )
                .with_smoother(SmoothingStyle::Linear(20.0))
                .with_unit(" Hz")
                .with_value_to_string(formatters::v2s_f32_rounded(2)),
                depth: percent_param("Depth", 0.7),
                // Capped at 0.7 to keep the resonance peak near 3x
                feedback: FloatParam::new(
                    "Feedback",
                    0.3,
                    FloatRange::Linear { min: 0.0, max: 0.7 },
                )
                .with_smoother(SmoothingStyle::Linear(20.0))
                .with_unit(" %")
                .with_value_to_string(formatters::v2s_f32_percentage(0))
                .with_string_to_value(formatters::s2v_f32_percentage()),
                mix: percent_param("Mix", 0.5),
            },
            crush: CrushParams {
                on: BoolParam::new("Bitcrusher On", false),
                bits: IntParam::new("Bits", 8, IntRange::Linear { min: 2, max: 16 })
                    .with_unit(" bit"),
                down: IntParam::new("Down", 1, IntRange::Linear { min: 1, max: 32 }).with_unit("x"),
                mix: percent_param("Mix", 1.0),
            },
            tapestop: TapeStopParams {
                on: BoolParam::new("Tape Stop On", false),
                stop: FloatParam::new(
                    "Stop",
                    800.0,
                    FloatRange::Skewed {
                        min: 100.0,
                        max: 3000.0,
                        factor: FloatRange::skew_factor(-1.0),
                    },
                )
                .with_unit(" ms")
                .with_value_to_string(formatters::v2s_f32_rounded(0)),
                start: FloatParam::new(
                    "Start",
                    300.0,
                    FloatRange::Skewed {
                        min: 50.0,
                        max: 2000.0,
                        factor: FloatRange::skew_factor(-1.0),
                    },
                )
                .with_unit(" ms")
                .with_value_to_string(formatters::v2s_f32_rounded(0)),
            },
            widener: WidenerParams {
                on: BoolParam::new("Widener On", false),
                width: FloatParam::new("Width", 1.0, FloatRange::Linear { min: 0.0, max: 2.0 })
                    .with_smoother(SmoothingStyle::Linear(20.0))
                    .with_unit(" %")
                    .with_value_to_string(formatters::v2s_f32_percentage(0))
                    .with_string_to_value(formatters::s2v_f32_percentage()),
            },
            output: gain_param("Output", -30.0, 12.0),
            group_tone: percent_param("Tone", 1.0),
            group_sat: percent_param("Sat", 1.0),
            group_dyn: percent_param("Dyn", 1.0),
            group_time: percent_param("Time", 1.0),
            eq_low: db_param("Low", 0.0, -12.0, 12.0),
            eq_low_hz: hz_param("LoHz", 120.0, 40.0, 400.0),
            eq_high: db_param("High", 0.0, -12.0, 12.0),
            eq_high_hz: hz_param("HiHz", 8000.0, 2000.0, 16_000.0),
            random_amount: percent_param("Amount", 1.0),
            random_range: percent_param("Range", 0.8),
            random_chance: percent_param("Chance", 1.0),
            random_mods: percent_param("Mods", 0.0),
        }
    }
}

impl Default for MultiFxRack {
    fn default() -> Self {
        Self {
            params: Arc::new(RackParams::default()),
            sample_rate: 44_100.0,
            svf: [Svf::default(); 2],
            delay_buf: [Vec::new(), Vec::new()],
            write_pos: 0,
            // Real sizes come from initialize(); these just keep the struct valid until then
            granulizer: fx::Granulizer::new(1),
            repeater: fx::Repeater::new(8, 0),
            reverser: extra::Reverser::new(44_100.0),
            shimmer: fx::Shimmer::new(44_100.0),
            color: color::ColorChain::new(44_100.0, BYPASS_FADE_MS),
            doubler: fx::Doubler::new(44_100.0),
            slap: fx::Slap::new(44_100.0),
            gated: fx::GatedReverb::new(44_100.0),
            chorus: extra::Chorus::new(44_100.0),
            flanger: extra::Flanger::new(44_100.0),
            phaser: extra::Phaser::new(44_100.0),
            crush: extra::Bitcrusher::new(44_100.0),
            widener: extra::Widener::new(44_100.0),
            tapestop: extra::TapeStop::new(44_100.0),
            shelf_eq: extra::ShelfEq::new(44_100.0),
            ramps: Ramps::new(44_100.0),
            amp_gain: GainCache::new(),
            tube_gain: GainCache::new(),
            triode_gain: GainCache::new(),
            tape_gain: GainCache::new(),
            gated_gain: GainCache::new(),
        }
    }
}

// Shell / bezel — desaturated so the LCD owns the hierarchy
const SHELL_BG: Color32 = Color32::from_rgb(0x3B, 0x35, 0x66);
const SHELL_DARK: Color32 = Color32::from_rgb(0x26, 0x21, 0x44);
const SHELL_LIGHT: Color32 = Color32::from_rgb(0x4F, 0x47, 0x80);
const BTN_DARK: Color32 = Color32::from_rgb(0x27, 0x22, 0x36);
const BTN_STROKE: Color32 = Color32::from_rgb(0x16, 0x13, 0x21);
const BTN_FACE_A: Color32 = Color32::from_rgb(0x36, 0x2F, 0x4A);
const BTN_FACE_B: Color32 = Color32::from_rgb(0x2F, 0x29, 0x40);
const POWER_LED_ON: Color32 = Color32::from_rgb(0x3D, 0xF0, 0x5A);
const POWER_LED_GLOW: Color32 = Color32::from_rgb(0x92, 0xFF, 0xA5);
const BEZEL_BG: Color32 = Color32::from_rgb(0x22, 0x21, 0x2D);
const BEZEL_BORDER: Color32 = Color32::from_rgb(0x13, 0x12, 0x1A);
const PANEL_FILL: Color32 = Color32::from_rgb(0x0C, 0x09, 0x17);

// LCD surfaces: ink-navy windows with cream text, like a GBA RPG menu, instead of black with neon
const LCD_BG: Color32 = Color32::from_rgb(0x12, 0x17, 0x22);
const CARD_ON: Color32 = Color32::from_rgb(0x1E, 0x27, 0x40);
const CARD_OFF: Color32 = Color32::from_rgb(0x0E, 0x12, 0x1B);
const LCD_WELL: Color32 = Color32::from_rgb(0x0A, 0x0E, 0x16);
const LCD_BORDER: Color32 = Color32::from_rgb(0x2E, 0x38, 0x57);
const BORDER_OFF: Color32 = Color32::from_rgb(0x1E, 0x25, 0x38);
const BORDER_HOVER: Color32 = Color32::from_rgb(0x46, 0x53, 0x7D);
const TRACK: Color32 = Color32::from_rgb(0x27, 0x30, 0x50);
const KNOB_BODY: Color32 = Color32::from_rgb(0x2A, 0x35, 0x58);
const KNOB_BORDER: Color32 = Color32::from_rgb(0x46, 0x53, 0x7D);
const FLOW: Color32 = Color32::from_rgb(0x3A, 0x45, 0x6B);

// Text — 3 steps of warm cream, all AA on CARD_ON/CARD_OFF and the lit card tints
const TEXT_1: Color32 = Color32::from_rgb(0xF0, 0xEA, 0xD0);
const TEXT_2: Color32 = Color32::from_rgb(0xBD, 0xB9, 0xA2);
const TEXT_3: Color32 = Color32::from_rgb(0x9A, 0x9A, 0x8C);
const FOCUS: Color32 = TEXT_1;
const ON_INK: Color32 = Color32::from_rgb(0x10, 0x14, 0x1F);

// Semantic accents — 5 groups, muted to the washed-out saturation of a GBA screen
const GRP_TONE: Color32 = Color32::from_rgb(0x6F, 0xA6, 0xD6);
const GRP_TONE_DIM: Color32 = Color32::from_rgb(0x3F, 0x64, 0x85);
const GRP_SAT: Color32 = Color32::from_rgb(0xD9, 0x95, 0x4F);
const GRP_SAT_DIM: Color32 = Color32::from_rgb(0x8A, 0x5A, 0x2E);
const GRP_DYN: Color32 = Color32::from_rgb(0xA6, 0xBC, 0x5A);
const GRP_DYN_DIM: Color32 = Color32::from_rgb(0x66, 0x75, 0x38);
const GRP_TIME: Color32 = Color32::from_rgb(0xA5, 0x8F, 0xD6);
const GRP_TIME_DIM: Color32 = Color32::from_rgb(0x66, 0x56, 0x8A);
const GRP_OUT: Color32 = Color32::from_rgb(0x6F, 0xCF, 0xA0);
const GRP_OUT_DIM: Color32 = Color32::from_rgb(0x3F, 0x80, 0x62);
// RANDOM is a utility, not an output stage: give it the shell's warm key color.
const GRP_UTIL: Color32 = Color32::from_rgb(0xD9, 0xCF, 0xA7);
const GRP_UTIL_DIM: Color32 = Color32::from_rgb(0x7A, 0x73, 0x58);

#[derive(Clone, Copy, PartialEq)]
pub enum Group {
    Tone,
    Sat,
    Dyn,
    Time,
    Out,
    Util,
}

impl Group {
    pub const fn color(self) -> Color32 {
        match self {
            Self::Tone => GRP_TONE,
            Self::Sat => GRP_SAT,
            Self::Dyn => GRP_DYN,
            Self::Time => GRP_TIME,
            Self::Out => GRP_OUT,
            Self::Util => GRP_UTIL,
        }
    }

    pub const fn dim(self) -> Color32 {
        match self {
            Self::Tone => GRP_TONE_DIM,
            Self::Sat => GRP_SAT_DIM,
            Self::Dyn => GRP_DYN_DIM,
            Self::Time => GRP_TIME_DIM,
            Self::Out => GRP_OUT_DIM,
            Self::Util => GRP_UTIL_DIM,
        }
    }
}

pub const CHAIN: [(&str, Group); 23] = [
    ("AMP", Group::Tone),
    ("TUBE", Group::Sat),
    ("DUAL TRIODE", Group::Sat),
    ("DRIVE", Group::Sat),
    ("COMP", Group::Dyn),
    ("TAPE", Group::Sat),
    ("CLIPPER", Group::Sat),
    ("FILTER", Group::Tone),
    ("GRANULIZER", Group::Time),
    ("BEAT REPEAT", Group::Dyn),
    ("REVERSER", Group::Time),
    ("DOUBLER", Group::Time),
    ("SLAP", Group::Time),
    ("DELAY", Group::Time),
    ("GATED VERB", Group::Dyn),
    ("SHIMMER", Group::Time),
    ("CHORUS", Group::Time),
    ("FLANGER", Group::Time),
    ("PHASER", Group::Time),
    ("BITCRUSH", Group::Sat),
    ("WIDENER", Group::Tone),
    ("TAPE STOP", Group::Dyn),
    ("OUTPUT", Group::Out),
];

const OUTPUT_INDEX: usize = 22;

const _: () = {
    assert!(CHAIN.len() == 23);
    assert!(matches!(CHAIN[OUTPUT_INDEX].1, Group::Out));
    // The last row is ..., OUTPUT spanning two columns, then the RANDOM utility card
    assert!(OUTPUT_INDEX % COLS == COLS - 3 && OUTPUT_INDEX / COLS == ROWS - 1);
    assert!(OUTPUT_INDEX % COLS + 2 == RANDOM_COL);
};

/// Cards per grid row
const COLS: usize = 5;
/// Grid rows: the chain plus OUTPUT's extra column and the RANDOM card fill 25 cells
const ROWS: usize = 5;
/// RANDOM sits right of OUTPUT's two-column span, outside the signal chain
const RANDOM_COL: usize = COLS - 1;

// Layout tokens (canvas 1436x700, lcd content 1192x600)
const CARD_W: f32 = 232.0;
const CARD_H: f32 = 100.0;
const CARD_GAP: f32 = 8.0;
const HEADER_H: f32 = 16.0;
const HEADER_GAP: f32 = 8.0;
const RAIL_H: f32 = 16.0;
const RAIL_GAP: f32 = 8.0;
const CARD_BORDER: f32 = 2.0;
const CARD_MARGIN: f32 = 6.0;
const RADIUS_CARD: u8 = 2;
const BADGE_STRIP_H: f32 = 2.0;
const CARD_HEADER_H: f32 = 16.0;
const KNOB_CELL_H: f32 = 64.0;
const KNOB_CELL_W: f32 = 40.0;
const KNOB_GAP: f32 = 4.0;
const KNOB_FACE: f32 = 36.0;
const KNOB_BODY_SZ: f32 = 16.0;
const PIP_RADIUS: f32 = 12.0;
const PIP_SIZE: f32 = 3.0;
const BADGE_W: f32 = 24.0;
const BADGE_H: f32 = 14.0;
const LAMP_RADIUS: f32 = 5.0;
/// Silkscreen is drawn on an 8 px grid, so text sizes are multiples of 8 to stay sharp.
const TEXT_SMALL: f32 = 8.0;
const TEXT_TITLE: f32 = 16.0;

/// The screen's pixel font, put first in the monospace family that all rack text uses. Tooltips
/// keep egui's proportional font. Silkscreen has capitals only, so labels render in caps.
fn rack_fonts() -> egui::FontDefinitions {
    let mut fonts = egui::FontDefinitions::default();
    fonts.font_data.insert(
        "silkscreen".to_owned(),
        Arc::new(egui::FontData::from_static(include_bytes!(
            "../assets/Silkscreen-Regular.ttf"
        ))),
    );
    fonts
        .families
        .entry(egui::FontFamily::Monospace)
        .or_default()
        .insert(0, "silkscreen".to_owned());
    fonts
}

/// Set by `card` before it draws its knobs: whether their labels and values are shown.
const REVEAL_ID: &str = "fxrack_reveal";
const RAIL_SLOT_GAP: f32 = 4.0;
const RAIL_SLOT_W: f32 = 48.0;

/// Centers of the shell's B and A buttons, shared by drawing and click handling.
fn shell_buttons(bounds: egui::Rect) -> (egui::Pos2, egui::Pos2) {
    let shell_rect = bounds.shrink2(egui::vec2(8.0_f32, 8.0_f32));
    (
        egui::pos2(
            shell_rect.right() - 86.0_f32,
            shell_rect.center().y + 10.0_f32,
        ),
        egui::pos2(
            shell_rect.right() - 48.0_f32,
            shell_rect.center().y - 22.0_f32,
        ),
    )
}

/// GBA shell: triggers, D-pad and buttons. Only A and B do anything.
/// `pressed` is `[b, a]`: a pressed button sits lower and a little smaller.
fn draw_gba_shell(painter: &egui::Painter, bounds: egui::Rect, pressed: [bool; 2]) {
    let shell_rect = bounds.shrink2(egui::vec2(8.0_f32, 8.0_f32));

    // L / R Shoulder Triggers
    let l_trig = egui::Rect::from_min_max(
        egui::pos2(shell_rect.left() + 32.0_f32, shell_rect.top() - 3.0_f32),
        egui::pos2(shell_rect.left() + 130.0_f32, shell_rect.top() + 6.0_f32),
    );
    let r_trig = egui::Rect::from_min_max(
        egui::pos2(shell_rect.right() - 130.0_f32, shell_rect.top() - 3.0_f32),
        egui::pos2(shell_rect.right() - 32.0_f32, shell_rect.top() + 6.0_f32),
    );
    painter.rect_filled(l_trig, 4_u8, BTN_FACE_B);
    painter.rect_stroke(
        l_trig,
        4_u8,
        egui::Stroke::new(2.0_f32, BTN_STROKE),
        egui::StrokeKind::Inside,
    );
    painter.rect_filled(r_trig, 4_u8, BTN_FACE_B);
    painter.rect_stroke(
        r_trig,
        4_u8,
        egui::Stroke::new(2.0_f32, BTN_STROKE),
        egui::StrokeKind::Inside,
    );

    // Main rounded indigo body
    painter.rect_filled(shell_rect, 34_u8, SHELL_BG);
    painter.rect_stroke(
        shell_rect,
        34_u8,
        egui::Stroke::new(3.0_f32, SHELL_DARK),
        egui::StrokeKind::Inside,
    );
    painter.line_segment(
        [
            egui::pos2(shell_rect.left() + 45.0_f32, shell_rect.top() + 3.0_f32),
            egui::pos2(shell_rect.right() - 45.0_f32, shell_rect.top() + 3.0_f32),
        ],
        egui::Stroke::new(2.0_f32, SHELL_LIGHT),
    );

    // Decorative D-Pad (Left side)
    let dpad_center = egui::pos2(
        shell_rect.left() + 68.0_f32,
        shell_rect.center().y - 8.0_f32,
    );
    let h_arm = egui::Rect::from_center_size(dpad_center, egui::vec2(50.0_f32, 18.0_f32));
    let v_arm = egui::Rect::from_center_size(dpad_center, egui::vec2(18.0_f32, 50.0_f32));
    painter.rect_filled(h_arm, 2_u8, BTN_DARK);
    painter.rect_filled(v_arm, 2_u8, BTN_DARK);
    painter.rect_stroke(
        h_arm,
        2_u8,
        egui::Stroke::new(2.0_f32, BTN_STROKE),
        egui::StrokeKind::Inside,
    );
    painter.rect_stroke(
        v_arm,
        2_u8,
        egui::Stroke::new(2.0_f32, BTN_STROKE),
        egui::StrokeKind::Inside,
    );
    painter.circle_filled(dpad_center, 5.0_f32, BTN_STROKE);

    let arrow_color = SHELL_LIGHT;
    painter.rect_filled(
        egui::Rect::from_center_size(
            dpad_center + egui::vec2(0.0_f32, -21.0_f32),
            egui::vec2(4.0_f32, 4.0_f32),
        ),
        0_u8,
        arrow_color,
    );
    painter.rect_filled(
        egui::Rect::from_center_size(
            dpad_center + egui::vec2(0.0_f32, 21.0_f32),
            egui::vec2(4.0_f32, 4.0_f32),
        ),
        0_u8,
        arrow_color,
    );
    painter.rect_filled(
        egui::Rect::from_center_size(
            dpad_center + egui::vec2(-21.0_f32, 0.0_f32),
            egui::vec2(4.0_f32, 4.0_f32),
        ),
        0_u8,
        arrow_color,
    );
    painter.rect_filled(
        egui::Rect::from_center_size(
            dpad_center + egui::vec2(21.0_f32, 0.0_f32),
            egui::vec2(4.0_f32, 4.0_f32),
        ),
        0_u8,
        arrow_color,
    );

    // A/B buttons (right side, slanted): A rolls RANDOM, B undoes
    let (b_center, a_center) = shell_buttons(bounds);
    let press = |down: bool| {
        if down {
            (egui::vec2(0.0_f32, 2.0_f32), 10.5_f32)
        } else {
            (egui::Vec2::ZERO, 12.0_f32)
        }
    };
    let ((b_off, b_r), (a_off, a_r)) = (press(pressed[0]), press(pressed[1]));

    painter.circle_filled(b_center, 15.0_f32, SHELL_DARK);
    painter.circle_filled(a_center, 15.0_f32, SHELL_DARK);

    painter.circle_filled(b_center + b_off, b_r, BTN_FACE_B);
    painter.circle_stroke(
        b_center + b_off,
        b_r,
        egui::Stroke::new(2.0_f32, BTN_STROKE),
    );
    painter.text(
        b_center + egui::vec2(0.0_f32, 20.0_f32),
        egui::Align2::CENTER_CENTER,
        "B",
        egui::FontId::monospace(TEXT_SMALL),
        TEXT_2,
    );

    painter.circle_filled(a_center + a_off, a_r, BTN_FACE_A);
    painter.circle_stroke(
        a_center + a_off,
        a_r,
        egui::Stroke::new(2.0_f32, BTN_STROKE),
    );
    painter.text(
        a_center + egui::vec2(0.0_f32, 20.0_f32),
        egui::Align2::CENTER_CENTER,
        "A",
        egui::FontId::monospace(TEXT_SMALL),
        TEXT_2,
    );

    // Speaker grille holes
    let speaker_origin = egui::pos2(
        shell_rect.right() - 78.0_f32,
        shell_rect.bottom() - 65.0_f32,
    );
    for row in 0..3 {
        for col in 0..3 {
            let hole = speaker_origin + egui::vec2(col as f32 * 8.0_f32, row as f32 * 8.0_f32);
            painter.circle_filled(hole, 2.0_f32, SHELL_DARK);
        }
    }

    // SELECT / START decorative pill buttons
    let select_rect = egui::Rect::from_center_size(
        egui::pos2(shell_rect.left() + 70.0_f32, shell_rect.bottom() - 60.0_f32),
        egui::vec2(22.0_f32, 8.0_f32),
    );
    let start_rect = egui::Rect::from_center_size(
        egui::pos2(shell_rect.left() + 70.0_f32, shell_rect.bottom() - 36.0_f32),
        egui::vec2(22.0_f32, 8.0_f32),
    );
    painter.rect_filled(select_rect, 4_u8, BTN_DARK);
    painter.rect_stroke(
        select_rect,
        4_u8,
        egui::Stroke::new(1.5_f32, BTN_STROKE),
        egui::StrokeKind::Inside,
    );
    painter.text(
        select_rect.center() + egui::vec2(0.0_f32, -10.0_f32),
        egui::Align2::CENTER_CENTER,
        "SELECT",
        egui::FontId::monospace(TEXT_SMALL),
        TEXT_2,
    );

    painter.rect_filled(start_rect, 4_u8, BTN_DARK);
    painter.rect_stroke(
        start_rect,
        4_u8,
        egui::Stroke::new(1.5_f32, BTN_STROKE),
        egui::StrokeKind::Inside,
    );
    painter.text(
        start_rect.center() + egui::vec2(0.0_f32, -10.0_f32),
        egui::Align2::CENTER_CENTER,
        "START",
        egui::FontId::monospace(TEXT_SMALL),
        TEXT_2,
    );
}

/// Screen bezel with power LED and stylized wordmark.
fn draw_screen_bezel(painter: &egui::Painter, bezel_rect: egui::Rect) {
    painter.rect_filled(bezel_rect, 14_u8, BEZEL_BG);
    painter.rect_stroke(
        bezel_rect,
        14_u8,
        egui::Stroke::new(2.5_f32, BEZEL_BORDER),
        egui::StrokeKind::Inside,
    );

    // Power LED
    let led_pos = egui::pos2(bezel_rect.left() + 26.0_f32, bezel_rect.top() + 15.0_f32);
    painter.circle_filled(led_pos, 5.0_f32, LCD_WELL);
    painter.circle_filled(led_pos, 3.5_f32, POWER_LED_ON);
    painter.circle_filled(
        led_pos - egui::vec2(1.0_f32, 1.0_f32),
        1.2_f32,
        POWER_LED_GLOW,
    );
    painter.text(
        led_pos + egui::vec2(10.0_f32, 0.0_f32),
        egui::Align2::LEFT_CENTER,
        "POWER",
        egui::FontId::monospace(TEXT_SMALL),
        TEXT_3,
    );

    // Wordmark below the screen: MULTI FX ADVANCE
    let wordmark_y = bezel_rect.bottom() - 14.0_f32;
    painter.text(
        // The two words meet at the bezel's center, whatever their widths
        egui::pos2(bezel_rect.center().x - 5.0_f32, wordmark_y),
        egui::Align2::RIGHT_CENTER,
        "MULTI FX",
        egui::FontId::monospace(TEXT_TITLE),
        Color32::from_rgb(0xd2, 0xd8, 0xeb),
    );
    painter.text(
        egui::pos2(bezel_rect.center().x + 5.0_f32, wordmark_y),
        egui::Align2::LEFT_CENTER,
        "ADVANCE",
        egui::FontId::monospace(TEXT_TITLE),
        Color32::from_rgb(0x3e, 0x8f, 0xf7),
    );
}

/// One rack module: fixed 232x112 card with a 2px group strip, index badge,
/// on/off lamp and exactly five 40px knob slots.
fn card(
    ui: &mut egui::Ui,
    rect: egui::Rect,
    index: usize,
    title: &str,
    group: Group,
    on: Option<&BoolParam>,
    setter: &ParamSetter,
    focused: bool,
    add_knobs: impl FnOnce(&mut egui::Ui, bool) -> bool,
) -> bool {
    let mut card_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(rect)
            .layout(egui::Layout::top_down(egui::Align::Min))
            .id_salt(("fx_card", index)),
    );
    card_ui.set_clip_rect(rect.intersect(ui.clip_rect()));

    let hit = card_ui.interact(rect, card_ui.id().with("hit"), egui::Sense::click());
    let hovered =
        card_ui.rect_contains_pointer(rect) && card_ui.ctx().dragged_id().is_none();
    // Clicking anywhere on the card that isn't a knob turns the module on or off
    let clicked = hit.clicked();
    if clicked {
        if let Some(param) = on {
            setter.begin_set_parameter(param);
            setter.set_parameter(param, !param.value());
            setter.end_set_parameter(param);
        }
        card_ui.memory_mut(|m| {
            m.data
                .insert_temp(egui::Id::new("fxrack_focus"), index)
        });
    }
    if let Some(param) = on {
        hit.on_hover_text(if param.value() {
            "On (click to bypass)"
        } else {
            "Bypassed (click to turn on)"
        });
    }

    let content = rect.shrink(CARD_BORDER + CARD_MARGIN);
    let header = egui::Rect::from_min_size(
        egui::pos2(content.left(), content.top() + 2.0_f32),
        egui::vec2(content.width(), CARD_HEADER_H),
    );
    let knob_row = egui::Rect::from_min_size(
        egui::pos2(content.left(), header.bottom() + 6.0_f32),
        // Down to the card's inner edge, so the larger OUTPUT knob's value text isn't clipped
        egui::vec2(
            content.width(),
            content.bottom() - header.bottom() - 6.0_f32,
        ),
    );

    let badge_rect = egui::Rect::from_min_size(
        egui::pos2(header.left(), header.top() + 1.0_f32),
        egui::vec2(BADGE_W, BADGE_H),
    );
    // Where the on/off lamp sits
    let toggle_rect = egui::Rect::from_center_size(
        egui::pos2(header.right() - CARD_HEADER_H * 0.5, header.center().y),
        egui::vec2(CARD_HEADER_H, CARD_HEADER_H),
    );


    let enabled = on.map_or(true, |param| param.value());

    let painter = card_ui.painter().with_clip_rect(rect);
    // An enabled card lights up in its group color; a bypassed one stays dark
    let (fill, border) = if enabled {
        // OUTPUT and RANDOM are always available, so they stay quiet and leave the glow to the
        // modules that are actually switched on
        let base = if index == OUTPUT_INDEX || index == CHAIN.len() {
            0.08
        } else {
            0.2
        };
        let glow = if hovered || focused { base + 0.1 } else { base };
        (CARD_ON.lerp_to_gamma(group.color(), glow), group.color())
    } else if hovered || focused {
        (CARD_OFF, BORDER_HOVER)
    } else {
        (CARD_OFF, BORDER_OFF)
    };
    painter.rect_filled(rect, RADIUS_CARD, fill);
    painter.rect_stroke(
        rect,
        RADIUS_CARD,
        egui::Stroke::new(CARD_BORDER, border),
        egui::StrokeKind::Inside,
    );

    let mut knobs_ui = card_ui.new_child(
        egui::UiBuilder::new()
            .max_rect(knob_row)
            .layout(egui::Layout::top_down(egui::Align::Min))
            .id_salt("knobs"),
    );
    knobs_ui.set_clip_rect(knob_row.intersect(card_ui.clip_rect()));
    // Labels and values stay hidden on a bypassed card until the pointer is over it, so the
    // default all-off rack reads as a clean field of knobs instead of 170 lines of small text
    let reveal = enabled || card_ui.rect_contains_pointer(rect) || focused;
    knobs_ui.memory_mut(|m| m.data.insert_temp(egui::Id::new(REVEAL_ID), reveal));
    let active = add_knobs(&mut knobs_ui, enabled);

    // Group strip (3px while a knob is being dragged)
    let strip_h = if active { 3.0_f32 } else { BADGE_STRIP_H };
    let strip = egui::Rect::from_min_size(
        rect.min + egui::vec2(CARD_BORDER, CARD_BORDER),
        egui::vec2(rect.width() - 2.0_f32 * CARD_BORDER, strip_h),
    );
    painter.rect_filled(
        strip,
        0_u8,
        if enabled { group.color() } else { group.dim() },
    );

    // Active border signal (drawn after the knobs, edge-only so it never covers them)
    if active {
        painter.rect_stroke(
            rect,
            RADIUS_CARD,
            egui::Stroke::new(2.0_f32, group.color()),
            egui::StrokeKind::Inside,
        );
    }

    // Index badge
    let badge_on = enabled || hovered || focused;
    if badge_on {
        painter.rect_filled(badge_rect, 0_u8, group.color());
    } else {
        painter.rect_filled(badge_rect, 0_u8, CARD_OFF);
        painter.rect_stroke(
            badge_rect,
            0_u8,
            egui::Stroke::new(1.0_f32, BORDER_OFF),
            egui::StrokeKind::Inside,
        );
    }
    painter.text(
        badge_rect.center(),
        egui::Align2::CENTER_CENTER,
        // The RANDOM card comes after the chain, so it has no number
        if index < CHAIN.len() {
            format!("{:02}", index + 1)
        } else {
            "RND".to_owned()
        },
        egui::FontId::monospace(TEXT_SMALL),
        if badge_on { ON_INK } else { TEXT_3 },
    );

    // Title
    let title_pos = egui::pos2(badge_rect.right() + 6.0_f32, header.center().y);
    let title_clip = egui::Rect::from_min_max(
        egui::pos2(title_pos.x, header.top()),
        egui::pos2(toggle_rect.left() - 4.0_f32, header.bottom()),
    );
    painter.with_clip_rect(title_clip).text(
        title_pos,
        egui::Align2::LEFT_CENTER,
        title,
        egui::FontId::monospace(TEXT_TITLE),
        if enabled { TEXT_1 } else { TEXT_2 },
    );

    // On/off lamp: lit in the group color when on, dark when bypassed. OUTPUT has no bypass
    if on.is_some() {
        let c = toggle_rect.center();
        if enabled {
            painter.circle_filled(c, LAMP_RADIUS, group.color());
        } else {
            painter.circle_filled(c, LAMP_RADIUS, LCD_WELL);
            painter.circle_stroke(c, LAMP_RADIUS, egui::Stroke::new(1.0_f32, BORDER_OFF));
        }
    }

    if focused {
        painter.rect_stroke(
            rect,
            RADIUS_CARD,
            egui::Stroke::new(2.0_f32, FOCUS),
            egui::StrokeKind::Inside,
        );
        painter.rect_stroke(
            rect.shrink(2.0_f32),
            RADIUS_CARD,
            egui::Stroke::new(1.0_f32, group.color()),
            egui::StrokeKind::Inside,
        );
    }
    clicked
}

/// Positioned knob inside a card's knob row.
fn knob_at<P: Param>(
    ui: &mut egui::Ui,
    slot: usize,
    param: &P,
    setter: &ParamSetter,
    group: Group,
    enabled: bool,
) -> bool {
    let base = ui.max_rect().min;
    let cell = egui::Rect::from_min_size(
        base + egui::vec2(slot as f32 * (KNOB_CELL_W + KNOB_GAP), 0.0_f32),
        egui::vec2(KNOB_CELL_W, KNOB_CELL_H),
    );
    knob_in(ui, cell, slot, 1.0, param, setter, group, enabled)
}

/// The OUTPUT knob is drawn larger; 1.3x is as big as the card's knob row fits with its labels.
const OUTPUT_KNOB_SCALE: f32 = 1.3;

#[allow(clippy::too_many_arguments)]
fn knob_in<P: Param>(
    ui: &mut egui::Ui,
    cell: egui::Rect,
    slot: usize,
    scale: f32,
    param: &P,
    setter: &ParamSetter,
    group: Group,
    enabled: bool,
) -> bool {
    let mut cell_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(cell)
            .layout(egui::Layout::top_down(egui::Align::Center))
            .id_salt(("knob", slot)),
    );
    cell_ui.set_clip_rect(cell.intersect(ui.clip_rect()));
    knob(&mut cell_ui, param, setter, group, enabled, scale)
}

/// Display names for knob labels that are too wide for a 40px slot at 10px mono.
fn label_display(name: &str) -> &str {
    match name {
        "Threshold" => "Thresh",
        "Resonance" => "Reso",
        "Feedback" => "Fdbk",
        "Release" => "Rel",
        "Density" => "Dens",
        "Shimmer" => "Shim",
        "Ceiling" => "Ceil",
        "Makeup" => "Mkup",
        "Treble" => "Treb",
        "Cutoff" => "Cut",
        other => other,
    }
}

/// Letter spacing needed to keep a 10px mono label inside the 40px cell.
fn label_spacing_for(width: f32, text: &str) -> f32 {
    let n = text.chars().count();
    if width <= KNOB_CELL_W || n < 2 {
        0.0_f32
    } else {
        ((KNOB_CELL_W - width) / (n - 1) as f32).clamp(-0.8_f32, 0.0_f32)
    }
}

fn label_spacing(painter: &egui::Painter, text: &str) -> f32 {
    let galley = painter.layout_no_wrap(
        text.to_owned(),
        egui::FontId::monospace(TEXT_SMALL),
        TEXT_2,
    );
    label_spacing_for(galley.size().x, text)
}

/// Center-aligned monospace text via LayoutJob (supports letter spacing for overflow).
fn draw_text(
    painter: &egui::Painter,
    center: egui::Pos2,
    text: &str,
    size: f32,
    color: Color32,
    spacing: f32,
) {
    if text.is_empty() {
        return;
    }
    let mut job = egui::text::LayoutJob::default();
    job.append(
        text,
        0.0_f32,
        egui::TextFormat {
            font_id: egui::FontId::monospace(size),
            color,
            extra_letter_spacing: spacing,
            ..Default::default()
        },
    );
    let galley = painter.layout_job(job);
    let pos = center - galley.size() * 0.5_f32;
    painter.galley(pos, galley, color);
}

/// Value text for a 40px cell: drop spaces and tighten letter spacing when it runs long.
fn value_display(raw: &str) -> (String, f32) {
    let shown = if raw.chars().count() > 6 {
        raw.replace(' ', "")
    } else {
        raw.to_owned()
    };
    let spacing = if shown.chars().count() > 6 {
        -0.4_f32
    } else {
        0.0_f32
    };
    (shown, spacing)
}

fn drag_normalized(current: f32, delta_y: f32) -> f32 {
    (current - delta_y * 0.005_f32).clamp(0.0_f32, 1.0_f32)
}

/// Rotary knob in a 40x64 cell: 36x36 well, 9 pips at r=12, 16x16 body.
/// Returns true while the knob is being dragged.
fn knob<P: Param>(
    ui: &mut egui::Ui,
    param: &P,
    setter: &ParamSetter,
    group: Group,
    enabled: bool,
    scale: f32,
) -> bool {
    let cell = ui.max_rect();
    let (rect, response) = ui.allocate_exact_size(
        egui::vec2(KNOB_FACE, KNOB_FACE) * scale,
        egui::Sense::click_and_drag(),
    );

    // Tracked unsnapped: reading the param back would undo small moves on stepped params
    let drag_id = response.id.with("drag");
    if response.drag_started() {
        setter.begin_set_parameter(param);
        let start = param.unmodulated_normalized_value();
        ui.memory_mut(|m| m.data.insert_temp(drag_id, start));
    }
    if response.dragged() {
        let current: f32 = ui
            .memory(|m| m.data.get_temp(drag_id))
            .unwrap_or_else(|| param.unmodulated_normalized_value());
        let normalized = drag_normalized(current, response.drag_delta().y);
        ui.memory_mut(|m| m.data.insert_temp(drag_id, normalized));
        setter.set_parameter_normalized(param, normalized);
    }
    if response.drag_stopped() {
        setter.end_set_parameter(param);
    }
    let active = response.dragged();
    // baseview hosts don't always report double clicks, so also time consecutive clicks
    let mut double_clicked = response.double_clicked();
    if response.clicked() {
        let now = ui.input(|i| i.time);
        let last: Option<f64> = ui.memory_mut(|m| {
            let last = m.data.get_temp(response.id);
            m.data.insert_temp(response.id, now);
            last
        });
        double_clicked |= last.is_some_and(|t| now - t < 0.4);
    }
    if double_clicked {
        setter.begin_set_parameter(param);
        setter.set_parameter(param, param.default_plain_value());
        setter.end_set_parameter(param);
    }

    let center = rect.center();
    let painter = ui.painter().with_clip_rect(cell);

    // Recessed well
    let well_rect = rect.shrink(2.0_f32);
    painter.rect_filled(well_rect, 2_u8, LCD_WELL);
    painter.rect_stroke(
        well_rect,
        2_u8,
        egui::Stroke::new(
            1.0_f32,
            if enabled { group.dim() } else { BORDER_OFF },
        ),
        egui::StrokeKind::Inside,
    );

    // 270-degree pixel pips
    let (start, sweep) = (0.75 * PI, 1.5 * PI);
    let norm = param.unmodulated_normalized_value();
    let num_pips = 9;
    for i in 0..num_pips {
        let t = i as f32 / (num_pips - 1) as f32;
        let a = start + sweep * t;
        let pip_pos = center + egui::vec2(a.cos(), a.sin()) * PIP_RADIUS * scale;
        let pip_color = if enabled && norm >= t - 0.05_f32 {
            group.color()
        } else {
            TRACK
        };
        let pip_rect =
            egui::Rect::from_center_size(pip_pos, egui::vec2(PIP_SIZE, PIP_SIZE) * scale);
        painter.rect_filled(pip_rect, 0_u8, pip_color);
    }

    // Knob body
    let body_rect =
        egui::Rect::from_center_size(center, egui::vec2(KNOB_BODY_SZ, KNOB_BODY_SZ) * scale);
    painter.rect_filled(body_rect, 2_u8, KNOB_BODY);
    painter.rect_stroke(
        body_rect,
        2_u8,
        egui::Stroke::new(1.0_f32, KNOB_BORDER),
        egui::StrokeKind::Inside,
    );

    // Pointer + center dot
    let angle = start + sweep * norm;
    let dir = egui::vec2(angle.cos(), angle.sin());
    painter.line_segment(
        [center, center + dir * 7.0_f32 * scale],
        egui::Stroke::new(2.0_f32, if enabled { group.color() } else { TEXT_3 }),
    );
    painter.circle_filled(center, 2.0_f32, TEXT_1);

    let raw = param.to_string();
    // A bypassed card only shows its knobs until the pointer is over it; see `card`
    let reveal = ui
        .memory(|m| m.data.get_temp::<bool>(egui::Id::new(REVEAL_ID)))
        .unwrap_or(true);
    // Dragging a knob takes the pointer off its card, and the value must stay readable meanwhile
    if reveal || response.dragged() {
        let label = label_display(param.name());
        let label_sp = label_spacing(&painter, label);
        draw_text(
            &painter,
            egui::pos2(cell.center().x, rect.bottom() + 7.0_f32),
            label,
            TEXT_SMALL,
            // TEXT_2 drops to about 4:1 on a lit card's tint
            if enabled { TEXT_1 } else { TEXT_2 },
            label_sp,
        );
        let (shown, spacing) = value_display(&raw);
        draw_text(
            &painter,
            egui::pos2(cell.center().x, rect.bottom() + 20.0_f32),
            &shown,
            TEXT_SMALL,
            if enabled { TEXT_1 } else { TEXT_2 },
            spacing,
        );
    }

    response.on_hover_text(raw);
    active
}

/// Segmented 1/4..1/32 control for the Beat Repeat division (one knob slot).
fn division_at(
    ui: &mut egui::Ui,
    slot: usize,
    param: &EnumParam<Division>,
    setter: &ParamSetter,
    group: Group,
    enabled: bool,
) -> bool {
    let base = ui.max_rect().min;
    let cell = egui::Rect::from_min_size(
        base + egui::vec2(slot as f32 * (KNOB_CELL_W + KNOB_GAP), 0.0_f32),
        egui::vec2(KNOB_CELL_W, KNOB_CELL_H),
    );
    let mut cell_ui = ui.new_child(
        egui::UiBuilder::new()
            .max_rect(cell)
            .layout(egui::Layout::top_down(egui::Align::Center))
            .id_salt(("div", slot)),
    );
    cell_ui.set_clip_rect(cell.intersect(ui.clip_rect()));
    let painter = cell_ui.painter().with_clip_rect(cell);

    let options = [
        ("1/4", Division::Quarter),
        ("1/8", Division::Eighth),
        ("1/16", Division::Sixteenth),
        ("1/32", Division::ThirtySecond),
    ];
    for (k, (label, div)) in options.iter().copied().enumerate() {
        let r = egui::Rect::from_min_size(
            egui::pos2(cell.left(), cell.top() + 2.0_f32 + k as f32 * 13.0_f32),
            egui::vec2(KNOB_CELL_W, 12.0_f32),
        );
        let resp = cell_ui.interact(r, cell_ui.id().with(("opt", k)), egui::Sense::click());
        let selected = param.value() == div;
        painter.rect_filled(r, 0_u8, if selected { group.color() } else { LCD_WELL });
        painter.rect_stroke(
            r,
            0_u8,
            egui::Stroke::new(
                1.0_f32,
                if selected {
                    group.color()
                } else {
                    BORDER_OFF
                },
            ),
            egui::StrokeKind::Inside,
        );
        painter.text(
            r.center(),
            egui::Align2::CENTER_CENTER,
            label,
            egui::FontId::monospace(TEXT_SMALL),
            if selected {
                ON_INK
            } else if enabled {
                TEXT_2
            } else {
                TEXT_3
            },
        );
        if resp.clicked() {
            setter.begin_set_parameter(param);
            setter.set_parameter(param, div);
            setter.end_set_parameter(param);
        }
    }
    draw_text(
        &painter,
        egui::pos2(cell.center().x, cell.top() + 58.0_f32),
        "DIV",
        TEXT_SMALL,
        TEXT_2,
        0.0_f32,
    );
    false
}

fn bypass_param(p: &RackParams, index: usize) -> Option<&BoolParam> {
    match index {
        0 => Some(&p.amp.on),
        1 => Some(&p.tube.on),
        2 => Some(&p.triode.on),
        3 => Some(&p.drive.on),
        4 => Some(&p.comp.on),
        5 => Some(&p.tape.on),
        6 => Some(&p.clipper.on),
        7 => Some(&p.filter.on),
        8 => Some(&p.grain.on),
        9 => Some(&p.repeat.on),
        10 => Some(&p.reverse.on),
        11 => Some(&p.doubler.on),
        12 => Some(&p.slap.on),
        13 => Some(&p.delay.on),
        14 => Some(&p.gated.on),
        15 => Some(&p.shimmer.on),
        16 => Some(&p.chorus.on),
        17 => Some(&p.flanger.on),
        18 => Some(&p.phaser.on),
        19 => Some(&p.crush.on),
        20 => Some(&p.widener.on),
        21 => Some(&p.tapestop.on),
        _ => None,
    }
}

/// Bypass switches and level trims are kept: randomizing them would jump the volume.
fn is_randomizable(id: &str) -> bool {
    !id.ends_with("_on")
        && !matches!(id, "out" | "amp_level" | "comp_makeup" | "drive")
        && !id.starts_with("rnd_")
        && !id.starts_with("grp_")
        && !id.starts_with("eq_")
}

/// Whether RANDOM may change this parameter, and so whether undo may put it back. Engaging Tape
/// Stop at random would silence the output, so that switch is never touched.
fn roll_can_change(id: &str, is_switch: bool) -> bool {
    if is_switch {
        id != "tstop_on"
    } else {
        is_randomizable(id)
    }
}

/// xorshift32 step returning r in [0, 1). The seed must be non-zero or it stays zero.
fn xorshift(state: &mut u32) -> f32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    // 24 bits: exact in f32 and never rounds up to 1.0
    (*state >> 8) as f32 / 16_777_216.0_f32
}

/// Moves a knob `amount` (0..1) of the way from where it is toward a random value. `range` (0..1)
/// is how much of the knob's span, centred on its middle, random values can land in.
fn random_target(current: f32, r: f32, amount: f32, range: f32) -> f32 {
    let target = 0.5 + (r - 0.5) * range;
    current + (target - current) * amount
}

fn nudge<P: Param>(setter: &ParamSetter, param: &P, r: f32, amount: f32, range: f32) {
    let v = random_target(param.unmodulated_normalized_value(), r, amount, range);
    setter.begin_set_parameter(param);
    setter.set_parameter_normalized(param, v);
    setter.end_set_parameter(param);
}

/// How many RANDOM rolls B can step back through.
const UNDO_DEPTH: usize = 16;
const UNDO_ID: &str = "fxrack_undo";
const FLASH_ID: &str = "fxrack_flash";

/// Every parameter's normalized value, in `param_map` order, switches included.
fn snapshot(params: &RackParams) -> Vec<f32> {
    params
        .param_map()
        .iter()
        // SAFETY: ptrs come from params.param_map() and the Arc<RackParams> outlives this call
        .map(|(_, ptr, _)| unsafe { ptr.unmodulated_normalized_value() })
        .collect()
}

/// Puts back every parameter a roll can change. The rest (output level, group macros, EQ, the
/// RANDOM knobs) keep whatever the user set since, so an undo never jumps the volume.
fn restore(setter: &ParamSetter, params: &RackParams, snap: &[f32]) {
    fn set<P: Param>(setter: &ParamSetter, param: &P, v: f32) {
        if (param.unmodulated_normalized_value() - v).abs() > 1e-6 {
            setter.begin_set_parameter(param);
            setter.set_parameter_normalized(param, v);
            setter.end_set_parameter(param);
        }
    }
    for ((id, ptr, _), &v) in params.param_map().into_iter().zip(snap) {
        if !roll_can_change(&id, matches!(ptr, ParamPtr::BoolParam(_))) {
            continue;
        }
        // SAFETY: ptrs come from params.param_map() and the Arc<RackParams> outlives this call
        match ptr {
            ParamPtr::FloatParam(ptr) => set(setter, unsafe { &*ptr }, v),
            ParamPtr::IntParam(ptr) => set(setter, unsafe { &*ptr }, v),
            ParamPtr::BoolParam(ptr) => set(setter, unsafe { &*ptr }, v),
            ParamPtr::EnumParam(ptr) => set(setter, unsafe { &*ptr }, v),
        }
    }
}

fn push_history(history: &mut Vec<Vec<f32>>, snap: Vec<f32>) {
    if history.len() == UNDO_DEPTH {
        history.remove(0);
    }
    history.push(snap);
}

fn undo_depth(ui: &egui::Ui) -> usize {
    ui.memory(|m| m.data.get_temp::<Vec<Vec<f32>>>(egui::Id::new(UNDO_ID)))
        .map_or(0, |h| h.len())
}

/// Starts the short screen flash that answers a roll or an undo.
fn flash(ui: &egui::Ui) {
    let now = ui.input(|i| i.time);
    ui.memory_mut(|m| m.data.insert_temp(egui::Id::new(FLASH_ID), now));
}

/// RANDOM: remembers the current settings first so B can bring them back.
fn roll(ui: &egui::Ui, setter: &ParamSetter, params: &RackParams) {
    let snap = snapshot(params);
    ui.memory_mut(|m| {
        let history = m
            .data
            .get_temp_mut_or_default::<Vec<Vec<f32>>>(egui::Id::new(UNDO_ID));
        push_history(history, snap);
    });
    randomize(setter, params, ui.input(|i| i.time).to_bits() as u32 | 1);
    flash(ui);
}

fn undo(ui: &egui::Ui, setter: &ParamSetter, params: &RackParams) {
    let snap = ui.memory_mut(|m| {
        m.data
            .get_temp_mut_or_default::<Vec<Vec<f32>>>(egui::Id::new(UNDO_ID))
            .pop()
    });
    if let Some(snap) = snap {
        restore(setter, params, &snap);
        flash(ui);
    }
}

fn randomize(setter: &ParamSetter, params: &RackParams, seed: u32) {
    let amount = params.random_amount.value();
    let range = params.random_range.value();
    let chance = params.random_chance.value();
    let mods = params.random_mods.value();
    let mut state = seed;
    for (id, ptr, _) in params.param_map() {
        // Always two draws, so one knob's result doesn't depend on what Chance did to the others
        let (pick, r) = (xorshift(&mut state), xorshift(&mut state));
        // SAFETY: ptrs come from params.param_map() and the Arc<RackParams> outlives this call
        match ptr {
            _ if !roll_can_change(&id, matches!(ptr, ParamPtr::BoolParam(_))) => {}
            ParamPtr::BoolParam(ptr) if pick < mods => {
                let param = unsafe { &*ptr };
                setter.begin_set_parameter(param);
                setter.set_parameter(param, !param.value());
                setter.end_set_parameter(param);
            }
            ParamPtr::BoolParam(_) => {}
            _ if pick >= chance => {}
            ParamPtr::FloatParam(ptr) => nudge(setter, unsafe { &*ptr }, r, amount, range),
            ParamPtr::IntParam(ptr) => nudge(setter, unsafe { &*ptr }, r, amount, range),
            ParamPtr::EnumParam(ptr) => nudge(setter, unsafe { &*ptr }, r, amount, range),
        }
    }
}

/// Which rail number is under a point `x` pixels from the rail's left edge. A gap counts as part
/// of the number to its left, so a drag never skips one.
fn rail_slot(x: f32) -> Option<usize> {
    let i = (x / (RAIL_SLOT_W + RAIL_SLOT_GAP)).floor();
    (i >= 0.0 && (i as usize) < CHAIN.len()).then_some(i as usize)
}

/// Cytomic TPT state variable filter, lowpass output.
#[derive(Default, Clone, Copy)]
struct Svf {
    ic1eq: f32,
    ic2eq: f32,
}

#[derive(Clone, Copy)]
struct SvfCoefs {
    a1: f32,
    a2: f32,
    a3: f32,
}

impl Svf {
    #[inline]
    fn coefs(cutoff: f32, q: f32, sample_rate: f32) -> SvfCoefs {
        let g = (PI * cutoff.min(sample_rate * 0.49) / sample_rate).tan();
        let k = 1.0 / q;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        SvfCoefs { a1, a2, a3 }
    }

    #[inline]
    fn lowpass_with(&mut self, v0: f32, c: SvfCoefs) -> f32 {
        let v3 = v0 - self.ic2eq;
        let v1 = c.a1 * self.ic1eq + c.a2 * v3;
        let v2 = self.ic2eq + c.a2 * self.ic1eq + c.a3 * v3;
        self.ic1eq = 2.0 * v1 - self.ic1eq;
        self.ic2eq = 2.0 * v2 - self.ic2eq;
        v2
    }

    #[cfg(test)]
    fn lowpass(&mut self, v0: f32, cutoff: f32, q: f32, sample_rate: f32) -> f32 {
        let c = Self::coefs(cutoff, q, sample_rate);
        self.lowpass_with(v0, c)
    }
}

impl Plugin for MultiFxRack {
    const NAME: &'static str = "Multi FX Rack";
    const VENDOR: &'static str = "sungha";
    const URL: &'static str = "";
    const EMAIL: &'static str = "";
    const VERSION: &'static str = env!("CARGO_PKG_VERSION");

    const AUDIO_IO_LAYOUTS: &'static [AudioIOLayout] = &[
        AudioIOLayout {
            main_input_channels: NonZeroU32::new(2),
            main_output_channels: NonZeroU32::new(2),
            ..AudioIOLayout::const_default()
        },
        AudioIOLayout {
            main_input_channels: NonZeroU32::new(1),
            main_output_channels: NonZeroU32::new(1),
            ..AudioIOLayout::const_default()
        },
    ];

    const SAMPLE_ACCURATE_AUTOMATION: bool = true;

    type SysExMessage = ();
    type BackgroundTask = ();

    fn params(&self) -> Arc<dyn Params> {
        self.params.clone()
    }

    fn editor(&mut self, _async_executor: AsyncExecutor<Self>) -> Option<Box<dyn Editor>> {
        let p = self.params.clone();
        create_egui_editor(
            self.params.editor_state.clone(),
            (),
            |egui_ctx, _| {
                let mut visuals = egui::Visuals::dark();
                visuals.panel_fill = PANEL_FILL;
                visuals.override_text_color = Some(TEXT_1);
                egui_ctx.set_visuals(visuals);
                egui_ctx.set_fonts(rack_fonts());
            },
            move |egui_ctx, setter, _state| {
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::default()
                            .fill(PANEL_FILL)
                            .inner_margin(0.0_f32),
                    )
                    .show(egui_ctx, |ui| {
                        let full_rect = ui.max_rect();
                        // The shell's A and B buttons: A rolls RANDOM, B undoes the last roll
                        let (b_center, a_center) = shell_buttons(full_rect);
                        let hit = |center: egui::Pos2, id: &str| {
                            ui.interact(
                                egui::Rect::from_center_size(
                                    center,
                                    egui::vec2(32.0_f32, 32.0_f32),
                                ),
                                ui.id().with(id),
                                egui::Sense::click(),
                            )
                        };
                        let (b_btn, a_btn) = (hit(b_center, "btn_b"), hit(a_center, "btn_a"));
                        let a_btn = a_btn.on_hover_text("A: RANDOM");
                        let b_btn = b_btn.on_hover_text("B: undo the last RANDOM");
                        if a_btn.clicked() {
                            roll(ui, setter, &p);
                        }
                        if b_btn.clicked() {
                            undo(ui, setter, &p);
                        }
                        draw_gba_shell(
                            ui.painter(),
                            full_rect,
                            [
                                b_btn.is_pointer_button_down_on(),
                                a_btn.is_pointer_button_down_on(),
                            ],
                        );

                        let bezel_rect = egui::Rect::from_min_max(
                            full_rect.min + egui::vec2(104.0_f32, 16.0_f32),
                            full_rect.min
                                + egui::vec2(
                                    full_rect.width() - 104.0_f32,
                                    full_rect.height() - 16.0_f32,
                                ),
                        );
                        draw_screen_bezel(ui.painter(), bezel_rect);

                        let lcd_rect = egui::Rect::from_min_max(
                            full_rect.min + egui::vec2(114.0_f32, 38.0_f32),
                            full_rect.min
                                + egui::vec2(
                                    full_rect.width() - 114.0_f32,
                                    full_rect.height() - 46.0_f32,
                                ),
                        );
                        ui.painter().rect_filled(lcd_rect, 4_u8, LCD_BG);
                        ui.painter().rect_stroke(
                            lcd_rect,
                            4_u8,
                            egui::Stroke::new(2.0_f32, LCD_BORDER),
                            egui::StrokeKind::Inside,
                        );

                        // 1436x700 canvas -> lcd 1208x616 -> content 1192x600
                        let content = lcd_rect.shrink(8.0_f32);
                        let focus: usize = ui.memory(|m| {
                            m.data
                                .get_temp(egui::Id::new("fxrack_focus"))
                                .unwrap_or(usize::MAX)
                        });

                        ui.allocate_new_ui(
                            egui::UiBuilder::new().max_rect(content),
                            |ui| {
                                let painter = ui.painter().clone();

                                // LCD header: title / undo count
                                let header = egui::Rect::from_min_size(
                                    content.min,
                                    egui::vec2(content.width(), HEADER_H),
                                );
                                painter.text(
                                    egui::pos2(header.left(), header.center().y),
                                    egui::Align2::LEFT_CENTER,
                                    "23-SLOT STEREO FX ENGINE",
                                    egui::FontId::monospace(TEXT_SMALL),
                                    TEXT_2,
                                );
                                painter.text(
                                    egui::pos2(header.right(), header.center().y),
                                    egui::Align2::RIGHT_CENTER,
                                    // B steps back through the last rolls; this counts how many remain
                                    format!("UNDO {:02}", undo_depth(ui)),
                                    egui::FontId::monospace(TEXT_SMALL),
                                    if undo_depth(ui) > 0 { GRP_OUT } else { TEXT_3 },
                                );

                                let grid = egui::pos2(
                                    content.left(),
                                    content.top() + HEADER_H + HEADER_GAP,
                                );
                                let row_step = CARD_H + CARD_GAP;

                                for row in 0..ROWS {
                                    for col in 0..COLS {
                                        let i = row * COLS + col;
                                        // The last row is only partly filled
                                        if i >= CHAIN.len() {
                                            break;
                                        }
                                        let (title, group) = CHAIN[i];
                                        let card_rect = egui::Rect::from_min_size(
                                            grid + egui::vec2(
                                                col as f32 * (CARD_W + CARD_GAP),
                                                row as f32 * row_step,
                                            ),
                                            egui::vec2(
                                                if i == OUTPUT_INDEX {
                                                    let span = (COLS - 1 - col) as f32;
                                                    span * CARD_W + (span - 1.0) * CARD_GAP
                                                } else {
                                                    CARD_W
                                                },
                                                CARD_H,
                                            ),
                                        );
                                        card(
                                            ui,
                                            card_rect,
                                            i,
                                            title,
                                            group,
                                            bypass_param(&p, i),
                                            setter,
                                            focus == i,
                                            |ui, on| {
                                                let mut a = false;
                                                match i {
                                                0 => {
                                                    a |= knob_at(ui, 0, &p.amp.gain, setter, group, on);
                                                    a |= knob_at(ui, 1, &p.amp.bass, setter, group, on);
                                                    a |= knob_at(ui, 2, &p.amp.mid, setter, group, on);
                                                    a |= knob_at(ui, 3, &p.amp.treble, setter, group, on);
                                                    a |= knob_at(ui, 4, &p.amp.level, setter, group, on);
                                                }
                                                1 => {
                                                    a |= knob_at(ui, 0, &p.tube.drive, setter, group, on);
                                                    a |= knob_at(ui, 1, &p.tube.bias, setter, group, on);
                                                    a |= knob_at(ui, 2, &p.tube.mix, setter, group, on);
                                                }
                                                2 => {
                                                    a |= knob_at(ui, 0, &p.triode.drive, setter, group, on);
                                                    a |= knob_at(ui, 1, &p.triode.bias, setter, group, on);
                                                    a |= knob_at(ui, 2, &p.triode.tone, setter, group, on);
                                                }
                                                3 => {
                                                    a |= knob_at(ui, 0, &p.drive.amount, setter, group, on);
                                                }
                                                4 => {
                                                    a |= knob_at(ui, 0, &p.comp.threshold, setter, group, on);
                                                    a |= knob_at(ui, 1, &p.comp.ratio, setter, group, on);
                                                    a |= knob_at(ui, 2, &p.comp.attack, setter, group, on);
                                                    a |= knob_at(ui, 3, &p.comp.release, setter, group, on);
                                                    a |= knob_at(ui, 4, &p.comp.makeup, setter, group, on);
                                                }
                                                5 => {
                                                    a |= knob_at(ui, 0, &p.tape.drive, setter, group, on);
                                                    a |= knob_at(ui, 1, &p.tape.squash, setter, group, on);
                                                    a |= knob_at(ui, 2, &p.tape.age, setter, group, on);
                                                    a |= knob_at(ui, 3, &p.tape.mix, setter, group, on);
                                                }
                                                6 => {
                                                    a |= knob_at(ui, 0, &p.clipper.ceiling, setter, group, on);
                                                }
                                                7 => {
                                                    a |= knob_at(ui, 0, &p.filter.cutoff, setter, group, on);
                                                    a |= knob_at(ui, 1, &p.filter.resonance, setter, group, on);
                                                }
                                                8 => {
                                                    a |= knob_at(ui, 0, &p.grain.size, setter, group, on);
                                                    a |= knob_at(ui, 1, &p.grain.density, setter, group, on);
                                                    a |= knob_at(ui, 2, &p.grain.spray, setter, group, on);
                                                    a |= knob_at(ui, 3, &p.grain.pitch, setter, group, on);
                                                    a |= knob_at(ui, 4, &p.grain.mix, setter, group, on);
                                                }
                                                9 => {
                                                    a |= division_at(ui, 0, &p.repeat.division, setter, group, on);
                                                    a |= knob_at(ui, 1, &p.repeat.mix, setter, group, on);
                                                }
                                                10 => {
                                                    a |= knob_at(ui, 0, &p.reverse.size, setter, group, on);
                                                    a |= knob_at(ui, 1, &p.reverse.mix, setter, group, on);
                                                }
                                                11 => {
                                                    a |= knob_at(ui, 0, &p.doubler.time, setter, group, on);
                                                    a |= knob_at(ui, 1, &p.doubler.depth, setter, group, on);
                                                    a |= knob_at(ui, 2, &p.doubler.width, setter, group, on);
                                                    a |= knob_at(ui, 3, &p.doubler.mix, setter, group, on);
                                                }
                                                12 => {
                                                    a |= knob_at(ui, 0, &p.slap.time, setter, group, on);
                                                    a |= knob_at(ui, 1, &p.slap.feedback, setter, group, on);
                                                    a |= knob_at(ui, 2, &p.slap.tone, setter, group, on);
                                                    a |= knob_at(ui, 3, &p.slap.mix, setter, group, on);
                                                }
                                                13 => {
                                                    a |= knob_at(ui, 0, &p.delay.time, setter, group, on);
                                                    a |= knob_at(ui, 1, &p.delay.feedback, setter, group, on);
                                                    a |= knob_at(ui, 2, &p.delay.mix, setter, group, on);
                                                }
                                                14 => {
                                                    a |= knob_at(ui, 0, &p.gated.size, setter, group, on);
                                                    a |= knob_at(ui, 1, &p.gated.threshold, setter, group, on);
                                                    a |= knob_at(ui, 2, &p.gated.hold, setter, group, on);
                                                    a |= knob_at(ui, 3, &p.gated.mix, setter, group, on);
                                                }
                                                15 => {
                                                    a |= knob_at(ui, 0, &p.shimmer.decay, setter, group, on);
                                                    a |= knob_at(ui, 1, &p.shimmer.amount, setter, group, on);
                                                    a |= knob_at(ui, 2, &p.shimmer.mix, setter, group, on);
                                                }
                                                16 => {
                                                    a |= knob_at(ui, 0, &p.chorus.rate, setter, group, on);
                                                    a |= knob_at(ui, 1, &p.chorus.depth, setter, group, on);
                                                    a |= knob_at(ui, 2, &p.chorus.mix, setter, group, on);
                                                }
                                                17 => {
                                                    a |= knob_at(ui, 0, &p.flanger.rate, setter, group, on);
                                                    a |= knob_at(ui, 1, &p.flanger.depth, setter, group, on);
                                                    a |= knob_at(ui, 2, &p.flanger.feedback, setter, group, on);
                                                    a |= knob_at(ui, 3, &p.flanger.mix, setter, group, on);
                                                }
                                                18 => {
                                                    a |= knob_at(ui, 0, &p.phaser.rate, setter, group, on);
                                                    a |= knob_at(ui, 1, &p.phaser.depth, setter, group, on);
                                                    a |= knob_at(ui, 2, &p.phaser.feedback, setter, group, on);
                                                    a |= knob_at(ui, 3, &p.phaser.mix, setter, group, on);
                                                }
                                                19 => {
                                                    a |= knob_at(ui, 0, &p.crush.bits, setter, group, on);
                                                    a |= knob_at(ui, 1, &p.crush.down, setter, group, on);
                                                    a |= knob_at(ui, 2, &p.crush.mix, setter, group, on);
                                                }
                                                20 => {
                                                    a |= knob_at(ui, 0, &p.widener.width, setter, group, on);
                                                }
                                                21 => {
                                                    a |= knob_at(ui, 0, &p.tapestop.stop, setter, group, on);
                                                    a |= knob_at(ui, 1, &p.tapestop.start, setter, group, on);
                                                }
                                                22 => {
                                                    let cell = egui::Rect::from_min_size(
                                                        ui.max_rect().min,
                                                        egui::vec2(
                                                            KNOB_CELL_W * OUTPUT_KNOB_SCALE,
                                                            ui.max_rect().height(),
                                                        ),
                                                    );
                                                    a |= knob_in(
                                                        ui,
                                                        cell,
                                                        0,
                                                        OUTPUT_KNOB_SCALE,
                                                        &p.output,
                                                        setter,
                                                        group,
                                                        on,
                                                    );
                                                    // Group macros, each in its group's color, after the Output knob
                                                    for (k, (param, grp)) in [
                                                        (&p.group_tone, Group::Tone),
                                                        (&p.group_sat, Group::Sat),
                                                        (&p.group_dyn, Group::Dyn),
                                                        (&p.group_time, Group::Time),
                                                    ]
                                                    .into_iter()
                                                    .enumerate()
                                                    {
                                                        let x = cell.right()
                                                            + 16.0_f32
                                                            + k as f32 * (KNOB_CELL_W + KNOB_GAP);
                                                        let knob_cell = egui::Rect::from_min_size(
                                                            egui::pos2(x, cell.top()),
                                                            egui::vec2(KNOB_CELL_W, KNOB_CELL_H),
                                                        );
                                                        a |= knob_in(
                                                            ui,
                                                            knob_cell,
                                                            k + 1,
                                                            1.0,
                                                            param,
                                                            setter,
                                                            grp,
                                                            on,
                                                        );
                                                    }
                                                    // Shelf EQ section, after the group macros
                                                    let eq_left = cell.right()
                                                        + 16.0_f32
                                                        + 4.0_f32 * (KNOB_CELL_W + KNOB_GAP)
                                                        + 16.0_f32;
                                                    for (k, param) in [
                                                        &p.eq_low,
                                                        &p.eq_low_hz,
                                                        &p.eq_high,
                                                        &p.eq_high_hz,
                                                    ]
                                                    .into_iter()
                                                    .enumerate()
                                                    {
                                                        let knob_cell = egui::Rect::from_min_size(
                                                            egui::pos2(
                                                                eq_left
                                                                    + k as f32
                                                                        * (KNOB_CELL_W + KNOB_GAP),
                                                                cell.top(),
                                                            ),
                                                            egui::vec2(KNOB_CELL_W, KNOB_CELL_H),
                                                        );
                                                        a |= knob_in(
                                                            ui,
                                                            knob_cell,
                                                            k + 5,
                                                            1.0,
                                                            param,
                                                            setter,
                                                            Group::Tone,
                                                            on,
                                                        );
                                                    }
                                                    // Dividers between the Output, group and EQ sections
                                                    for x in
                                                        [cell.right() + 8.0_f32, eq_left - 8.0_f32]
                                                    {
                                                        ui.painter().line_segment(
                                                            [
                                                                egui::pos2(x, cell.top() + 4.0_f32),
                                                                egui::pos2(
                                                                    x,
                                                                    cell.top() + KNOB_CELL_H,
                                                                ),
                                                            ],
                                                            egui::Stroke::new(1.0_f32, LCD_BORDER),
                                                        );
                                                    }
                                                }
                                                _ => {}
                                                }
                                                a
                                            },
                                        );
                                    }
                                }

                                // RANDOM isn't part of the signal chain
                                let random_index = CHAIN.len();
                                let random_rect = egui::Rect::from_min_size(
                                    grid + egui::vec2(
                                        RANDOM_COL as f32 * (CARD_W + CARD_GAP),
                                        (OUTPUT_INDEX / COLS) as f32 * row_step,
                                    ),
                                    egui::vec2(CARD_W, CARD_H),
                                );
                                let rolled = card(
                                    ui,
                                    random_rect,
                                    random_index,
                                    "RANDOM",
                                    Group::Util,
                                    None,
                                    setter,
                                    focus == random_index,
                                    |ui, on| {
                                        let group = Group::Util;
                                        let mut a = false;
                                        a |= knob_at(ui, 0, &p.random_amount, setter, group, on);
                                        a |= knob_at(ui, 1, &p.random_range, setter, group, on);
                                        a |= knob_at(ui, 2, &p.random_chance, setter, group, on);
                                        a |= knob_at(ui, 3, &p.random_mods, setter, group, on);
                                        a
                                    },
                                );
                                if rolled {
                                    roll(ui, setter, &p);
                                }
                                painter.text(
                                    egui::pos2(
                                        random_rect.right() - CARD_BORDER - CARD_MARGIN,
                                        random_rect.top() + CARD_BORDER + CARD_MARGIN + 10.0_f32,
                                    ),
                                    egui::Align2::RIGHT_CENTER,
                                    "CLICK TO ROLL",
                                    egui::FontId::monospace(TEXT_SMALL),
                                    TEXT_2,
                                );

                                // Flow triangles: only in the column gaps of each row
                                for row in 0..ROWS {
                                    for col in 0..COLS - 1 {
                                        if row * COLS + col + 1 >= CHAIN.len() {
                                            break;
                                        }
                                        let cx = grid.x
                                            + (col + 1) as f32 * CARD_W
                                            + col as f32 * CARD_GAP
                                            + CARD_GAP * 0.5_f32;
                                        let cy = grid.y
                                            + row as f32 * row_step
                                            + CARD_H * 0.5_f32;
                                        painter.add(egui::Shape::convex_polygon(
                                            vec![
                                                egui::pos2(cx - 3.0_f32, cy - 4.0_f32),
                                                egui::pos2(cx + 4.0_f32, cy),
                                                egui::pos2(cx - 3.0_f32, cy + 4.0_f32),
                                            ],
                                            FLOW,
                                            egui::Stroke::NONE,
                                        ));
                                    }
                                }

                                // Chain rail
                                let rail_top = grid.y + ROWS as f32 * row_step - CARD_GAP + RAIL_GAP;
                                let rail = egui::Rect::from_min_size(
                                    egui::pos2(content.left(), rail_top),
                                    egui::vec2(content.width(), RAIL_H),
                                );
                                // Click a number to turn its module on or off; drag across the
                                // numbers to give every one the state the first one got
                                let rail_resp =
                                    ui.interact(rail, ui.id().with("rail"), egui::Sense::click_and_drag());
                                let paint_id = egui::Id::new("fxrack_rail_paint");
                                // A new press always starts a new stroke, even if no frame ran
                                // between the last release and this press to clear the old one
                                if ui.input(|i| i.pointer.primary_pressed()) {
                                    ui.memory_mut(|m| m.data.remove::<bool>(paint_id));
                                }
                                if rail_resp.is_pointer_button_down_on() {
                                    let slot = ui
                                        .input(|i| i.pointer.interact_pos())
                                        .and_then(|pos| rail_slot(pos.x - rail.left()));
                                    if let Some(i) = slot {
                                        if let Some(b) = bypass_param(&p, i) {
                                            let paint = ui.memory_mut(|m| {
                                                *m.data.get_temp_mut_or(paint_id, !b.value())
                                            });
                                            if b.value() != paint {
                                                setter.begin_set_parameter(b);
                                                setter.set_parameter(b, paint);
                                                setter.end_set_parameter(b);
                                            }
                                        }
                                        ui.memory_mut(|m| {
                                            m.data.insert_temp(egui::Id::new("fxrack_focus"), i)
                                        });
                                    }
                                } else {
                                    ui.memory_mut(|m| m.data.remove::<bool>(paint_id));
                                }
                                for i in 0..CHAIN.len() {
                                    let g = CHAIN[i].1;
                                    let slot = egui::Rect::from_min_size(
                                        egui::pos2(
                                            rail.left()
                                                + i as f32 * (RAIL_SLOT_W + RAIL_SLOT_GAP),
                                            rail.top(),
                                        ),
                                        egui::vec2(RAIL_SLOT_W, RAIL_H),
                                    );
                                    let onp = bypass_param(&p, i).map_or(true, |b| b.value());
                                    painter.rect_filled(
                                        slot,
                                        0_u8,
                                        if onp { g.color() } else { BORDER_OFF },
                                    );
                                    if i > 0 && i % COLS == 0 {
                                        let x = slot.left() - RAIL_SLOT_GAP * 0.5_f32;
                                        painter.line_segment(
                                            [
                                                egui::pos2(x, rail.top()),
                                                egui::pos2(x, rail.bottom()),
                                            ],
                                            egui::Stroke::new(1.0_f32, LCD_BORDER),
                                        );
                                    }
                                    let label = if i == OUTPUT_INDEX {
                                        "OUT".to_owned()
                                    } else {
                                        format!("{:02}", i + 1)
                                    };
                                    painter.text(
                                        slot.center(),
                                        egui::Align2::CENTER_CENTER,
                                        label,
                                        egui::FontId::monospace(TEXT_SMALL),
                                        if onp { ON_INK } else { TEXT_2 },
                                    );
                                }
                            },
                        );

                        // Quick brightening of the screen after a roll or an undo, drawn over the cards
                        let flash_age = ui
                            .memory(|m| m.data.get_temp::<f64>(egui::Id::new(FLASH_ID)))
                            .map(|at| ui.input(|i| i.time) - at);
                        if let Some(age) = flash_age.filter(|age| *age < 0.25) {
                            ui.ctx().request_repaint();
                            ui.painter().rect_filled(
                                lcd_rect,
                                4_u8,
                                Color32::from_white_alpha((40.0 * (1.0 - age / 0.25)) as u8),
                            );
                        }

                        // Wrap markers in the right shell margin
                        let grid_y = content.top() + HEADER_H + HEADER_GAP;
                        let row_step = CARD_H + CARD_GAP;
                        for row in 1..ROWS {
                            let y = grid_y + row as f32 * row_step - CARD_GAP * 0.5_f32;
                            ui.painter().text(
                                egui::pos2(lcd_rect.right() + 14.0_f32, y),
                                egui::Align2::LEFT_CENTER,
                                format!("> {:02}", row * COLS + 1),
                                egui::FontId::monospace(TEXT_SMALL),
                                TEXT_2,
                            );
                        }
                    });
            },
        )
    }

    fn initialize(
        &mut self,
        _audio_io_layout: &AudioIOLayout,
        buffer_config: &BufferConfig,
        _context: &mut impl InitContext<Self>,
    ) -> bool {
        self.sample_rate = buffer_config.sample_rate;
        let len = (self.sample_rate * MAX_DELAY_SECONDS) as usize + 1;
        self.delay_buf = [vec![0.0; len], vec![0.0; len]];
        let history = (self.sample_rate * MAX_HISTORY_SECONDS) as usize;
        self.granulizer = fx::Granulizer::new(history);
        let repeat_fade = (self.sample_rate * REPEAT_FADE_MS / 1000.0) as usize;
        self.repeater = fx::Repeater::new(history, repeat_fade);
        self.reverser = extra::Reverser::new(self.sample_rate);
        self.shimmer = fx::Shimmer::new(self.sample_rate);
        self.color = color::ColorChain::new(self.sample_rate, BYPASS_FADE_MS);
        self.doubler = fx::Doubler::new(self.sample_rate);
        self.slap = fx::Slap::new(self.sample_rate);
        self.gated = fx::GatedReverb::new(self.sample_rate);
        self.chorus = extra::Chorus::new(self.sample_rate);
        self.flanger = extra::Flanger::new(self.sample_rate);
        self.phaser = extra::Phaser::new(self.sample_rate);
        self.crush = extra::Bitcrusher::new(self.sample_rate);
        self.widener = extra::Widener::new(self.sample_rate);
        self.tapestop = extra::TapeStop::new(self.sample_rate);
        self.shelf_eq = extra::ShelfEq::new(self.sample_rate);
        self.ramps = Ramps::new(self.sample_rate);
        true
    }

    fn reset(&mut self) {
        self.svf = [Svf::default(); 2];
        self.delay_buf.iter_mut().for_each(|buf| buf.fill(0.0));
        self.write_pos = 0;
        self.granulizer.reset();
        self.repeater.reset();
        self.reverser.reset();
        self.shimmer.reset();
        self.color.reset();
        self.doubler.reset();
        self.slap.reset();
        self.gated.reset();
        self.chorus.reset();
        self.flanger.reset();
        self.phaser.reset();
        self.crush.reset();
        self.widener.reset();
        self.tapestop.reset();
        self.shelf_eq.reset();
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        let p = &self.params;
        let sr = self.sample_rate;
        let delay_len = self.delay_buf[0].len();
        // Hosts without a transport (or a bogus one) fall back to 120 BPM
        let bpm = context
            .transport()
            .tempo
            .filter(|t| t.is_finite() && *t >= 20.0)
            .unwrap_or(120.0) as f32;
        let slice = (60.0 / bpm * p.repeat.division.value().beats() * sr) as usize;
        let grain_size = (p.grain.size.value() / 1000.0 * sr) as usize;
        let grain_spray = p.grain.spray.value() / 1000.0 * sr;
        let grain_rate = 2f32.powf(p.grain.pitch.value() / 12.0);
        let comp_attack_ms = p.comp.attack.value();
        let comp_release_ms = p.comp.release.value();
        let gate_hold = (p.gated.hold.value() / 1000.0 * sr) as usize;
        let crush_bits = p.crush.bits.value() as f32;
        let crush_down = p.crush.down.value() as f32;
        let tstop_stop_ms = p.tapestop.stop.value();
        let tstop_start_ms = p.tapestop.start.value();

        for mut frame in buffer.iter_samples() {
            let filter_on = self.ramps.filter.next(p.filter.on.value());
            let grain_on = self.ramps.grain.next(p.grain.on.value());
            let repeat_on = self.ramps.repeat.next(p.repeat.on.value());
            let reverse_on = self.ramps.reverse.next(p.reverse.on.value());
            let delay_on = self.ramps.delay.next(p.delay.on.value());
            let shimmer_on = self.ramps.shimmer.next(p.shimmer.on.value());
            let doubler_on = self.ramps.doubler.next(p.doubler.on.value());
            let slap_on = self.ramps.slap.next(p.slap.on.value());
            let gated_on = self.ramps.gated.next(p.gated.on.value());
            let chorus_on = self.ramps.chorus.next(p.chorus.on.value());
            let flanger_on = self.ramps.flanger.next(p.flanger.on.value());
            let phaser_on = self.ramps.phaser.next(p.phaser.on.value());
            let crush_on = self.ramps.crush.next(p.crush.on.value());
            let widen_on = self.ramps.widen.next(p.widener.on.value());
            // Smoothers are only advanced for modules that are on or fading out: stepping all ~75
            // of them every sample cost 0.6% of a core even with everything bypassed. One that sat
            // still while its module was off just finishes its glide when the module comes back.
            let out_gain = p.output.smoothed.next();
            let g = color::GroupAmounts {
                tone: p.group_tone.smoothed.next(),
                sat: p.group_sat.smoothed.next(),
                dynamics: p.group_dyn.smoothed.next(),
                time: p.group_time.smoothed.next(),
            };

            let mut x = input_frame(frame.iter_mut().map(|sample| *sample));

            // Bypassed modules are skipped entirely; while fading they crossfade dry/wet
            let color_on = p.amp.on.value()
                || p.tube.on.value()
                || p.triode.on.value()
                || p.drive.on.value()
                || p.comp.on.value()
                || p.tape.on.value()
                || p.clipper.on.value();
            if color_on || !self.color.is_idle() {
                let color_frame = color::ColorFrame {
                    amp_on: p.amp.on.value(),
                    amp_gain: self.amp_gain.get(p.amp.gain.smoothed.next()),
                    amp_level: p.amp.level.smoothed.next(),
                    amp_bass_db: p.amp.bass.smoothed.next(),
                    amp_mid_db: p.amp.mid.smoothed.next(),
                    amp_treble_db: p.amp.treble.smoothed.next(),
                    tube_on: p.tube.on.value(),
                    tube_drive: self.tube_gain.get(p.tube.drive.smoothed.next()),
                    tube_bias: p.tube.bias.smoothed.next(),
                    tube_mix: p.tube.mix.smoothed.next(),
                    triode_on: p.triode.on.value(),
                    triode_drive: self.triode_gain.get(p.triode.drive.smoothed.next()),
                    triode_bias: p.triode.bias.smoothed.next(),
                    triode_tone_hz: p.triode.tone.smoothed.next(),
                    drive_on: p.drive.on.value(),
                    drive_gain: p.drive.amount.smoothed.next(),
                    comp_on: p.comp.on.value(),
                    comp_threshold_db: p.comp.threshold.smoothed.next(),
                    comp_ratio: p.comp.ratio.smoothed.next(),
                    comp_attack_ms,
                    comp_release_ms,
                    comp_makeup_db: p.comp.makeup.smoothed.next(),
                    tape_on: p.tape.on.value(),
                    tape_drive: self.tape_gain.get(p.tape.drive.smoothed.next()),
                    tape_squash: p.tape.squash.smoothed.next(),
                    tape_age: p.tape.age.smoothed.next(),
                    tape_mix: p.tape.mix.smoothed.next(),
                    clip_on: p.clipper.on.value(),
                    clip_ceiling: p.clipper.ceiling.smoothed.next(),
                };
                self.color.process(&mut x, &color_frame, &g);
            }
            if filter_on > 0.0 {
                let cutoff = p.filter.cutoff.smoothed.next();
                let q = p.filter.resonance.smoothed.next();
                let c = Svf::coefs(cutoff, q, sr);
                for ch in 0..2 {
                    let wet = self.svf[ch].lowpass_with(x[ch], c);
                    x[ch] += (wet - x[ch]) * filter_on * g.tone;
                }
            }
            // The granulizer and repeater always run, so their history stays current
            let grain_mix = if grain_on > 0.0 {
                p.grain.mix.smoothed.next() * grain_on * g.time
            } else {
                0.0
            };
            self.granulizer.process(
                &mut x,
                grain_size,
                p.grain.density.value(),
                grain_spray,
                grain_rate,
                grain_mix,
                sr,
                grain_on > 0.0,
            );
            let repeat_mix = if repeat_on > 0.0 {
                p.repeat.mix.smoothed.next() * repeat_on * g.dynamics
            } else {
                0.0
            };
            self.repeater
                .process(&mut x, repeat_on > 0.0, slice, repeat_mix);
            if reverse_on > 0.0 {
                let mix = p.reverse.mix.smoothed.next() * reverse_on * g.time;
                self.reverser
                    .process(&mut x, p.reverse.size.smoothed.next(), mix, sr);
            }
            if doubler_on > 0.0 {
                let d = &p.doubler;
                self.doubler.process(
                    &mut x,
                    d.time.smoothed.next(),
                    d.depth.smoothed.next(),
                    d.width.smoothed.next(),
                    d.mix.smoothed.next() * doubler_on * g.time,
                    sr,
                );
            }
            if slap_on > 0.0 {
                let s = &p.slap;
                self.slap.process(
                    &mut x,
                    s.time.smoothed.next(),
                    s.feedback.smoothed.next(),
                    s.tone.smoothed.next(),
                    s.mix.smoothed.next() * slap_on * g.time,
                    sr,
                );
            }
            if delay_on > 0.0 {
                let delay_time = p.delay.time.smoothed.next();
                let feedback = p.delay.feedback.smoothed.next();
                let mix = p.delay.mix.smoothed.next() * delay_on * g.time;
                // The Hermite read touches two samples past the read point, so stay 2 behind
                let delay_samples = (delay_time / 1000.0 * sr).clamp(2.0, (delay_len - 3) as f32);
                let mut read_pos = self.write_pos as f32 - delay_samples;
                if read_pos < 0.0 {
                    read_pos += delay_len as f32;
                }
                if read_pos >= delay_len as f32 {
                    read_pos -= delay_len as f32;
                }
                for ch in 0..2 {
                    let buf = &mut self.delay_buf[ch];
                    let wet = fx::read_hermite(buf, read_pos);
                    buf[self.write_pos] = x[ch] + wet * feedback;
                    x[ch] += (wet - x[ch]) * mix;
                }
            }
            if gated_on > 0.0 {
                let gt = &p.gated;
                self.gated.process(
                    &mut x,
                    gt.size.smoothed.next(),
                    self.gated_gain.get(gt.threshold.smoothed.next()),
                    gate_hold,
                    gt.mix.smoothed.next() * gated_on * g.dynamics,
                    sr,
                );
            }
            if shimmer_on > 0.0 {
                let sh = &p.shimmer;
                self.shimmer.process(
                    &mut x,
                    sh.decay.smoothed.next(),
                    sh.amount.smoothed.next(),
                    sh.mix.smoothed.next() * shimmer_on * g.time,
                );
            }
            if chorus_on > 0.0 {
                let c = &p.chorus;
                self.chorus.process(
                    &mut x,
                    c.rate.smoothed.next(),
                    c.depth.smoothed.next(),
                    c.mix.smoothed.next() * chorus_on * g.time,
                    sr,
                );
            }
            if flanger_on > 0.0 {
                let f = &p.flanger;
                self.flanger.process(
                    &mut x,
                    f.rate.smoothed.next(),
                    f.depth.smoothed.next(),
                    f.feedback.smoothed.next(),
                    f.mix.smoothed.next() * flanger_on * g.time,
                    sr,
                );
            }
            if phaser_on > 0.0 {
                let ph = &p.phaser;
                self.phaser.process(
                    &mut x,
                    ph.rate.smoothed.next(),
                    ph.depth.smoothed.next(),
                    ph.feedback.smoothed.next(),
                    ph.mix.smoothed.next() * phaser_on * g.time,
                    sr,
                );
            }
            if crush_on > 0.0 {
                let mix = p.crush.mix.smoothed.next() * crush_on * g.sat;
                self.crush.process(&mut x, crush_bits, crush_down, mix);
            }
            if widen_on > 0.0 {
                // Width eases back to 1.0 (unchanged) while bypassing
                let width = p.widener.width.smoothed.next();
                self.widener
                    .process(&mut x, 1.0 + (width - 1.0) * widen_on * g.tone);
            }
            // Always runs: it records the input even while out of the way, so a stop can start at once
            self.tapestop.process(
                &mut x,
                p.tapestop.on.value(),
                tstop_stop_ms,
                tstop_start_ms,
                sr,
            );
            self.shelf_eq.process(
                &mut x,
                p.eq_low.smoothed.next(),
                p.eq_low_hz.smoothed.next(),
                p.eq_high.smoothed.next(),
                p.eq_high_hz.smoothed.next(),
            );

            for (ch, sample) in frame.iter_mut().enumerate() {
                *sample = x[ch] * out_gain;
            }
            self.write_pos += 1;
            if self.write_pos == delay_len {
                self.write_pos = 0;
            }

            // Skipped modules keep their old state, so drop it or re-enabling replays stale audio
            if self.ramps.filter.ended() {
                self.svf = [Svf::default(); 2];
            }
            if self.ramps.reverse.ended() {
                self.reverser.reset();
            }
            if self.ramps.doubler.ended() {
                self.doubler.reset();
            }
            if self.ramps.slap.ended() {
                self.slap.reset();
            }
            if self.ramps.delay.ended() {
                self.delay_buf.iter_mut().for_each(|buf| buf.fill(0.0));
            }
            if self.ramps.gated.ended() {
                self.gated.reset();
            }
            if self.ramps.shimmer.ended() {
                self.shimmer.reset();
            }
            if self.ramps.chorus.ended() {
                self.chorus.reset();
            }
            if self.ramps.flanger.ended() {
                self.flanger.reset();
            }
            if self.ramps.phaser.ended() {
                self.phaser.reset();
            }
            if self.ramps.crush.ended() {
                self.crush.reset();
            }
        }

        // Feedback effects ring on after the input stops, so keep the host from suspending us
        if p.delay.on.value()
            || p.shimmer.on.value()
            || p.slap.on.value()
            || p.gated.on.value()
            || p.tapestop.on.value()
        {
            ProcessStatus::KeepAlive
        } else {
            ProcessStatus::Normal
        }
    }
}

fn db_to_gain(db: f32) -> f32 {
    util::db_to_gain(db)
}

/// Host samples validated once here: one NaN would otherwise stick in every filter and delay line
/// until the plugin is reset. Mono input feeds both sides, or stereo modules would see it halved.
fn input_frame(mut samples: impl Iterator<Item = f32>) -> fx::Frame {
    let mut next = move || samples.next().map(|s| if s.is_finite() { s } else { 0.0 });
    let left = next().unwrap_or(0.0);
    [left, next().unwrap_or(left)]
}

impl ClapPlugin for MultiFxRack {
    const CLAP_ID: &'static str = "com.sungha.multi-fx-rack";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("23-slot channel strip: amp, tube, triode, drive, comp, tape, clipper, filter, granulizer, beat repeat, reverser, doubler, slap, delay, gated reverb, shimmer, chorus, flanger, phaser, bitcrusher, widener, tape stop");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Stereo,
        ClapFeature::Mono,
        ClapFeature::Distortion,
        ClapFeature::Compressor,
        ClapFeature::Chorus,
        ClapFeature::Filter,
        ClapFeature::Granular,
        ClapFeature::Glitch,
        ClapFeature::Delay,
        ClapFeature::Reverb,
        ClapFeature::PitchShifter,
    ];
}

impl Vst3Plugin for MultiFxRack {
    const VST3_CLASS_ID: [u8; 16] = *b"MultiFxRackSungh";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[
        Vst3SubCategory::Fx,
        Vst3SubCategory::Distortion,
        Vst3SubCategory::Dynamics,
        Vst3SubCategory::Filter,
        Vst3SubCategory::Delay,
        Vst3SubCategory::Reverb,
    ];
}

nih_export_clap!(MultiFxRack);
nih_export_vst3!(MultiFxRack);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn input_frame_blocks_non_finite_samples_and_doubles_mono() {
        assert_eq!(input_frame([f32::NAN, 0.5].into_iter()), [0.0, 0.5]);
        assert_eq!(
            input_frame([f32::INFINITY, -f32::INFINITY].into_iter()),
            [0.0, 0.0]
        );
        assert_eq!(input_frame([0.25].into_iter()), [0.25, 0.25]);
    }

    #[test]
    fn a_fresh_instance_has_every_module_bypassed() {
        for (id, ptr, _) in RackParams::default().param_map() {
            if let ParamPtr::BoolParam(param) = ptr {
                assert!(!unsafe { &*param }.value(), "{id} defaults to on");
            }
        }
    }

    #[test]
    fn drag_normalized_moves_and_clamps() {
        // Only covers the math; that knob() keeps the unsnapped value for stepped params
        // (Pitch) is not tested, check it by dragging Pitch slowly in the standalone.
        let moved = (0..9).fold(0.5, |v, _| drag_normalized(v, -1.0));
        assert!(moved - 0.5 > 1.0 / 24.0, "moved = {moved}");
        assert_eq!(drag_normalized(0.999, -10.0), 1.0);
    }

    #[test]
    fn lowpass_passes_dc_and_blocks_nyquist() {
        let mut svf = Svf::default();
        let dc = (0..4000)
            .map(|_| svf.lowpass(1.0, 1000.0, 0.707, 48_000.0))
            .last()
            .unwrap();
        assert!((dc - 1.0).abs() < 1e-3, "dc = {dc}");

        let mut svf = Svf::default();
        let nyq = (0..4000)
            .map(|i| svf.lowpass(if i % 2 == 0 { 1.0 } else { -1.0 }, 1000.0, 0.707, 48_000.0))
            .skip(3000)
            .fold(0.0f32, |m, y| m.max(y.abs()));
        assert!(nyq < 0.01, "nyquist peak = {nyq}");
    }

    #[test]
    fn knob_text_fits_40px_cell() {
        let ctx = egui::Context::default();
        ctx.set_fonts(rack_fonts());
        ctx.begin_pass(egui::RawInput::default());
        let width = |text: &str| {
            ctx.fonts(|f| {
                f.layout_no_wrap(text.to_owned(), egui::FontId::monospace(TEXT_SMALL), TEXT_2)
                    .size()
                    .x
            })
        };
        let params = RackParams::default();
        for (id, ptr, _) in params.param_map() {
            // Bypass toggles and the Division selector are not drawn as knobs
            if id.ends_with("_on") || id == "rpt_div" {
                continue;
            }
            let name = unsafe { ptr.name() };
            let label = label_display(name);
            let w = width(label);
            let fitted = w + label_spacing_for(w, label) * (label.chars().count() - 1) as f32;
            assert!(
                fitted <= KNOB_CELL_W + 0.01,
                "label {label} ({id}): {fitted:.2}px"
            );

            for step in 0..=100 {
                let raw = unsafe { ptr.normalized_value_to_string(step as f32 / 100.0, true) };
                let (shown, spacing) = value_display(&raw);
                let fitted = width(&shown) + spacing * (shown.chars().count() - 1) as f32;
                assert!(
                    fitted <= KNOB_CELL_W + 0.01,
                    "value {raw:?} of {id}: {fitted:.2}px"
                );
            }
        }
        let _ = ctx.end_pass();
    }

    #[test]
    fn randomizable_skips_bypass_and_level_trims() {
        for id in [
            "amp_on",
            "out",
            "amp_level",
            "comp_makeup",
            "drive",
            "rnd_amt",
            "rnd_mods",
        ] {
            assert!(!is_randomizable(id), "{id}");
        }
        // tube_drive shares the "drive" suffix but is not the excluded trim
        for id in ["grn_pitch", "dly_time", "tube_drive"] {
            assert!(is_randomizable(id), "{id}");
        }
    }

    #[test]
    fn random_amount_and_range_shape_the_jump() {
        assert_eq!(random_target(0.3, 0.9, 0.0, 0.8), 0.3);
        // Full amount lands on the random value itself; range 0.8 maps r 0..1 onto 0.1..0.9
        assert!((random_target(0.3, 1.0, 1.0, 0.8) - 0.9).abs() < 1e-6);
        assert!((random_target(0.3, 0.0, 1.0, 0.8) - 0.1).abs() < 1e-6);
        // A quarter of the way from 0.3 toward 0.9
        assert!((random_target(0.3, 1.0, 0.25, 0.8) - 0.45).abs() < 1e-6);
        // Range 0 always aims at the middle of the knob
        assert!((random_target(0.3, 0.97, 1.0, 0.0) - 0.5).abs() < 1e-6);
    }

    #[test]
    fn undo_and_random_leave_level_eq_and_tape_stop_alone() {
        for id in ["out", "grp_time", "eq_low", "rnd_amt", "amp_level"] {
            assert!(!roll_can_change(id, false), "{id}");
        }
        assert!(!roll_can_change("tstop_on", true));
        assert!(roll_can_change("amp_on", true));
        assert!(roll_can_change("dly_time", false));
    }

    #[test]
    fn undo_history_keeps_the_newest_sixteen_and_a_snapshot_covers_every_param() {
        let mut history = vec![];
        for i in 0..(UNDO_DEPTH + 3) {
            push_history(&mut history, vec![i as f32]);
        }
        assert_eq!(history.len(), UNDO_DEPTH);
        // The oldest three fell off; the last pushed is on top
        assert_eq!(history[0], vec![3.0]);
        assert_eq!(history.last(), Some(&vec![(UNDO_DEPTH + 2) as f32]));

        let params = RackParams::default();
        let snap = snapshot(&params);
        assert_eq!(snap.len(), params.param_map().len());
        assert!(snap.iter().all(|v| (0.0..=1.0).contains(v)));
    }

    #[test]
    fn rail_slot_maps_gaps_left_and_stops_at_the_last_number() {
        let pitch = RAIL_SLOT_W + RAIL_SLOT_GAP;
        assert_eq!(rail_slot(0.0), Some(0));
        assert_eq!(rail_slot(RAIL_SLOT_W + 1.0), Some(0));
        assert_eq!(rail_slot(pitch * 3.5), Some(3));
        assert_eq!(rail_slot(pitch * CHAIN.len() as f32), None);
        assert_eq!(rail_slot(-1.0), None);
    }

    #[test]
    fn xorshift_stays_in_knob_range() {
        let mut state = 1;
        let values: Vec<f32> = (0..1000)
            .map(|_| xorshift(&mut state) * 0.8 + 0.1)
            .collect();
        assert!(values.iter().all(|v| (0.1_f32..0.9_f32).contains(v)));
        assert!(values.iter().any(|v| *v != values[0]));
    }

    #[test]
    fn every_chain_slot_but_output_has_a_bypass() {
        use std::collections::HashSet;
        let params = RackParams::default();
        for i in 0..CHAIN.len() {
            assert_eq!(
                bypass_param(&params, i).is_some(),
                i != OUTPUT_INDEX,
                "slot {i}"
            );
        }
        let titles: HashSet<&str> = CHAIN.iter().map(|(t, _)| *t).collect();
        assert_eq!(titles.len(), CHAIN.len());
    }
}
