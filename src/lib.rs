use nih_plug::prelude::*;
use nih_plug_egui::egui::Color32;
use nih_plug_egui::{create_egui_editor, egui, EguiState};
use std::f32::consts::PI;
use std::sync::Arc;

mod color;
mod fx;

const MAX_DELAY_SECONDS: f32 = 2.0;
/// History length for the granulizer and beat repeater (covers 1/4 note down to 30 BPM).
const MAX_HISTORY_SECONDS: f32 = 2.0;
const BYPASS_FADE_MS: f32 = 10.0;
const REPEAT_FADE_MS: f32 = 4.0;

/// Serial chain: Amp -> Tube -> Dual Triode -> Drive -> Comp -> Tape -> Clipper -> Filter ->
/// Granulizer -> Beat Repeat -> Doubler -> Slap -> Delay -> Gated Reverb -> Shimmer -> Output.
pub struct MultiFxRack {
    params: Arc<RackParams>,
    sample_rate: f32,
    svf: [Svf; 2],
    delay_buf: [Vec<f32>; 2],
    write_pos: usize,
    granulizer: fx::Granulizer,
    repeater: fx::Repeater,
    shimmer: fx::Shimmer,
    drive_aa: [fx::Adaa; 2],
    clip_aa: [fx::Adaa; 2],
    amp: color::Amp,
    tube: color::Tube,
    triode: color::DualTriode,
    comp: color::Compressor,
    tape: color::Tape,
    doubler: fx::Doubler,
    slap: fx::Slap,
    gated: fx::GatedReverb,
    ramps: Ramps,
    /// Shimmer state is cleared once after its bypass fade ends, so re-enabling starts clean
    shimmer_dirty: bool,
}

/// One bypass fade per module.
struct Ramps {
    amp: fx::Ramp,
    tube: fx::Ramp,
    triode: fx::Ramp,
    comp: fx::Ramp,
    tape: fx::Ramp,
    doubler: fx::Ramp,
    slap: fx::Ramp,
    gated: fx::Ramp,
    drive: fx::Ramp,
    clip: fx::Ramp,
    filter: fx::Ramp,
    grain: fx::Ramp,
    repeat: fx::Ramp,
    delay: fx::Ramp,
    shimmer: fx::Ramp,
}

impl Ramps {
    fn new(sr: f32) -> Self {
        let r = || fx::Ramp::new(sr, BYPASS_FADE_MS);
        Self {
            amp: r(),
            tube: r(),
            triode: r(),
            comp: r(),
            tape: r(),
            doubler: r(),
            slap: r(),
            gated: r(),
            drive: r(),
            clip: r(),
            filter: r(),
            grain: r(),
            repeat: r(),
            delay: r(),
            shimmer: r(),
        }
    }
}

#[derive(Params)]
pub struct RackParams {
    #[persist = "editor-state-v2"]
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
    #[id = "out"]
    output: FloatParam,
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
    .with_value_to_string(formatters::v2s_f32_gain_to_db(2))
    .with_string_to_value(formatters::s2v_f32_gain_to_db())
}

impl Default for RackParams {
    fn default() -> Self {
        Self {
            editor_state: EguiState::from_size(1260, 640),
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
                release: ms_param("Release", 120.0, 10.0, 1000.0),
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
                on: BoolParam::new("Drive On", true),
                amount: gain_param("Drive", 0.0, 36.0),
            },
            clipper: ClipperParams {
                on: BoolParam::new("Clipper On", false),
                ceiling: gain_param("Ceiling", -24.0, 0.0),
            },
            filter: FilterParams {
                on: BoolParam::new("Filter On", true),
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
                .with_value_to_string(formatters::v2s_f32_hz_then_khz(2))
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
            output: gain_param("Output", -30.0, 12.0),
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
            shimmer: fx::Shimmer::new(44_100.0),
            drive_aa: [fx::Adaa::default(); 2],
            clip_aa: [fx::Adaa::default(); 2],
            amp: color::Amp::default(),
            tube: color::Tube::default(),
            triode: color::DualTriode::default(),
            comp: color::Compressor::default(),
            tape: color::Tape::default(),
            doubler: fx::Doubler::new(44_100.0),
            slap: fx::Slap::new(44_100.0),
            gated: fx::GatedReverb::new(44_100.0),
            ramps: Ramps::new(44_100.0),
            shimmer_dirty: false,
        }
    }
}

const SHELL_BG: Color32 = Color32::from_rgb(0x5a, 0x4f, 0xcf);
const SHELL_DARK: Color32 = Color32::from_rgb(0x3b, 0x2f, 0x8f);
const SHELL_LIGHT: Color32 = Color32::from_rgb(0x76, 0x6b, 0xe8);
const BTN_DARK: Color32 = Color32::from_rgb(0x27, 0x22, 0x36);
const BTN_STROKE: Color32 = Color32::from_rgb(0x16, 0x13, 0x21);
const BTN_FACE_A: Color32 = Color32::from_rgb(0x36, 0x2f, 0x4a);
const BTN_FACE_B: Color32 = Color32::from_rgb(0x2f, 0x29, 0x40);
const POWER_LED_ON: Color32 = Color32::from_rgb(0x3d, 0xf0, 0x5a);
const POWER_LED_GLOW: Color32 = Color32::from_rgb(0x92, 0xff, 0xa5);

const BEZEL_BG: Color32 = Color32::from_rgb(0x22, 0x21, 0x2d);
const BEZEL_BORDER: Color32 = Color32::from_rgb(0x13, 0x12, 0x1a);
const LCD_BG: Color32 = Color32::from_rgb(0x0e, 0x21, 0x1b);
const LCD_CARD: Color32 = Color32::from_rgb(0x14, 0x2d, 0x25);
const LCD_WELL: Color32 = Color32::from_rgb(0x09, 0x18, 0x13);
const LCD_BORDER: Color32 = Color32::from_rgb(0x24, 0x4d, 0x3f);
const TRACK: Color32 = Color32::from_rgb(0x1b, 0x3a, 0x30);
const KNOB_BODY: Color32 = Color32::from_rgb(0x1e, 0x3e, 0x33);
const KNOB_BORDER: Color32 = Color32::from_rgb(0x2f, 0x63, 0x52);
const LCD_TEXT: Color32 = Color32::from_rgb(0xc2, 0xec, 0xda);
const LCD_TEXT_DIM: Color32 = Color32::from_rgb(0x6e, 0x9f, 0x8d);

/// Decorative GBA shell, triggers, D-pad, and buttons.
fn draw_gba_shell(painter: &egui::Painter, bounds: egui::Rect) {
    let shell_rect = bounds.shrink2(egui::vec2(8.0_f32, 6.0_f32));

    // L / R Shoulder Triggers
    let l_trig = egui::Rect::from_min_max(
        egui::pos2(shell_rect.left() + 32.0_f32, shell_rect.top() - 3.0_f32),
        egui::pos2(shell_rect.left() + 130.0_f32, shell_rect.top() + 6.0_f32),
    );
    let r_trig = egui::Rect::from_min_max(
        egui::pos2(shell_rect.right() - 130.0_f32, shell_rect.top() - 3.0_f32),
        egui::pos2(shell_rect.right() - 32.0_f32, shell_rect.top() + 6.0_f32),
    );
    painter.rect_filled(l_trig, 4_u8, Color32::from_rgb(0xc2, 0xc7, 0xd0));
    painter.rect_stroke(
        l_trig,
        4_u8,
        egui::Stroke::new(2.0_f32, Color32::from_rgb(0x84, 0x8a, 0x94)),
        egui::StrokeKind::Inside,
    );
    painter.rect_filled(r_trig, 4_u8, Color32::from_rgb(0xc2, 0xc7, 0xd0));
    painter.rect_stroke(
        r_trig,
        4_u8,
        egui::Stroke::new(2.0_f32, Color32::from_rgb(0x84, 0x8a, 0x94)),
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
    let h_arm = egui::Rect::from_center_size(dpad_center, egui::vec2(58.0_f32, 20.0_f32));
    let v_arm = egui::Rect::from_center_size(dpad_center, egui::vec2(20.0_f32, 58.0_f32));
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
    painter.circle_filled(dpad_center, 6.0_f32, BTN_STROKE);

    let arrow_color = Color32::from_rgb(0x49, 0x41, 0x5a);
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

    // Decorative A/B buttons (Right side, slanted)
    let b_center = egui::pos2(
        shell_rect.right() - 86.0_f32,
        shell_rect.center().y + 10.0_f32,
    );
    let a_center = egui::pos2(
        shell_rect.right() - 48.0_f32,
        shell_rect.center().y - 22.0_f32,
    );

    painter.circle_filled(b_center, 18.0_f32, SHELL_DARK);
    painter.circle_filled(a_center, 18.0_f32, SHELL_DARK);

    painter.circle_filled(b_center, 15.0_f32, BTN_FACE_B);
    painter.circle_stroke(b_center, 15.0_f32, egui::Stroke::new(2.0_f32, BTN_STROKE));
    painter.text(
        b_center + egui::vec2(0.0_f32, 23.0_f32),
        egui::Align2::CENTER_CENTER,
        "B",
        egui::FontId::monospace(12.0),
        Color32::from_rgb(0x35, 0x2b, 0x7a),
    );

    painter.circle_filled(a_center, 15.0_f32, BTN_FACE_A);
    painter.circle_stroke(a_center, 15.0_f32, egui::Stroke::new(2.0_f32, BTN_STROKE));
    painter.text(
        a_center + egui::vec2(0.0_f32, 23.0_f32),
        egui::Align2::CENTER_CENTER,
        "A",
        egui::FontId::monospace(12.0),
        Color32::from_rgb(0x35, 0x2b, 0x7a),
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
        select_rect.center() + egui::vec2(0.0_f32, -9.0_f32),
        egui::Align2::CENTER_CENTER,
        "SELECT",
        egui::FontId::monospace(7.0),
        Color32::from_rgb(0x38, 0x2e, 0x82),
    );

    painter.rect_filled(start_rect, 4_u8, BTN_DARK);
    painter.rect_stroke(
        start_rect,
        4_u8,
        egui::Stroke::new(1.5_f32, BTN_STROKE),
        egui::StrokeKind::Inside,
    );
    painter.text(
        start_rect.center() + egui::vec2(0.0_f32, -9.0_f32),
        egui::Align2::CENTER_CENTER,
        "START",
        egui::FontId::monospace(7.0),
        Color32::from_rgb(0x38, 0x2e, 0x82),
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
    painter.circle_filled(led_pos, 5.0_f32, Color32::from_rgb(0x13, 0x2c, 0x19));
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
        egui::FontId::monospace(8.0),
        Color32::from_rgb(0x7e, 0x7e, 0x90),
    );

    // Wordmark below the screen: MULTI FX ADVANCE
    let wordmark_y = bezel_rect.bottom() - 14.0_f32;
    painter.text(
        egui::pos2(bezel_rect.center().x - 30.0_f32, wordmark_y),
        egui::Align2::CENTER_CENTER,
        "MULTI FX",
        egui::FontId::monospace(11.0),
        Color32::from_rgb(0xd2, 0xd8, 0xeb),
    );
    painter.text(
        egui::pos2(bezel_rect.center().x + 36.0_f32, wordmark_y),
        egui::Align2::CENTER_CENTER,
        "ADVANCE",
        egui::FontId::monospace(12.0),
        Color32::from_rgb(0x3e, 0x8f, 0xf7),
    );
}

/// One rack module: pixel-art card with 2px border, monospace title, bypass toggle, and dimming.
fn card(
    ui: &mut egui::Ui,
    title: &str,
    accent: Color32,
    on: Option<&BoolParam>,
    setter: &ParamSetter,
    add_knobs: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::default()
        .fill(LCD_CARD)
        .corner_radius(2_u8)
        .inner_margin(6.0_f32)
        .stroke(egui::Stroke::new(2.0_f32, LCD_BORDER))
        .show(ui, |ui| {
            // The frame inherits the row's horizontal layout; stack header above knobs instead
            ui.vertical(|ui| {
                ui.horizontal(|ui| {
                    ui.label(
                        egui::RichText::new(title)
                            .font(egui::FontId::monospace(10.0))
                            .strong()
                            .color(accent),
                    );
                    if let Some(param) = on {
                        let mut enabled = param.value();
                        if ui
                            .checkbox(&mut enabled, "")
                            .on_hover_text(param.name())
                            .changed()
                        {
                            setter.begin_set_parameter(param);
                            setter.set_parameter(param, enabled);
                            setter.end_set_parameter(param);
                        }
                    }
                });
                ui.add_space(4.0_f32);
                if on.is_some_and(|param| !param.value()) {
                    ui.multiply_opacity(0.35_f32);
                }
                ui.horizontal(add_knobs);
            });
        });
}

/// Rotary knob: chunky square-ish pixel knob with discrete step pips, vertical drag, double-click reset.
fn knob<P: Param>(ui: &mut egui::Ui, param: &P, setter: &ParamSetter, accent: Color32) {
    let layout = egui::Layout::top_down(egui::Align::Center);
    ui.allocate_ui_with_layout(egui::vec2(52.0_f32, 88.0_f32), layout, |ui| {
        let (rect, response) = ui.allocate_exact_size(
            egui::vec2(42.0_f32, 42.0_f32),
            egui::Sense::click_and_drag(),
        );

        if response.drag_started() {
            setter.begin_set_parameter(param);
        }
        if response.dragged() {
            let normalized = (param.unmodulated_normalized_value()
                - response.drag_delta().y * 0.005_f32)
                .clamp(0.0_f32, 1.0_f32);
            setter.set_parameter_normalized(param, normalized);
        }
        if response.drag_stopped() {
            setter.end_set_parameter(param);
        }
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
        let painter = ui.painter();

        // Recessed knob well with 2px pixel border
        let well_rect = rect.shrink(2.0_f32);
        painter.rect_filled(well_rect, 2_u8, LCD_WELL);
        painter.rect_stroke(
            well_rect,
            2_u8,
            egui::Stroke::new(2.0_f32, LCD_BORDER),
            egui::StrokeKind::Inside,
        );

        // 270° sweep pixel-stepped indicator pips
        let (start, sweep) = (0.75 * PI, 1.5 * PI);
        let norm = param.unmodulated_normalized_value();
        let num_pips = 9;
        for i in 0..num_pips {
            let t = i as f32 / (num_pips - 1) as f32;
            let a = start + sweep * t;
            let pip_pos = center + egui::vec2(a.cos(), a.sin()) * 15.0_f32;
            let pip_color = if norm >= t - 0.05_f32 { accent } else { TRACK };
            let pip_rect = egui::Rect::from_center_size(pip_pos, egui::vec2(3.0_f32, 3.0_f32));
            painter.rect_filled(pip_rect, 0_u8, pip_color);
        }

        // Chunky square knob body
        let body_rect = egui::Rect::from_center_size(center, egui::vec2(18.0_f32, 18.0_f32));
        painter.rect_filled(body_rect, 2_u8, KNOB_BODY);
        painter.rect_stroke(
            body_rect,
            2_u8,
            egui::Stroke::new(2.0_f32, KNOB_BORDER),
            egui::StrokeKind::Inside,
        );

        // Angle pointer
        let angle = start + sweep * norm;
        let dir = egui::vec2(angle.cos(), angle.sin());
        painter.line_segment(
            [center, center + dir * 7.0_f32],
            egui::Stroke::new(2.0_f32, accent),
        );
        painter.circle_filled(center, 2.0_f32, LCD_TEXT);

        ui.add_space(2.0_f32);
        ui.label(
            egui::RichText::new(param.name())
                .font(egui::FontId::monospace(9.0))
                .color(LCD_TEXT_DIM),
        );
        ui.label(
            egui::RichText::new(param.to_string())
                .font(egui::FontId::monospace(9.0))
                .color(LCD_TEXT),
        );
    });
}

/// Cytomic TPT state variable filter, lowpass output.
#[derive(Default, Clone, Copy)]
struct Svf {
    ic1eq: f32,
    ic2eq: f32,
}

impl Svf {
    fn lowpass(&mut self, v0: f32, cutoff: f32, q: f32, sample_rate: f32) -> f32 {
        let g = (PI * cutoff.min(sample_rate * 0.49) / sample_rate).tan();
        let k = 1.0 / q;
        let a1 = 1.0 / (1.0 + g * (g + k));
        let a2 = g * a1;
        let a3 = g * a2;
        let v3 = v0 - self.ic2eq;
        let v1 = a1 * self.ic1eq + a2 * v3;
        let v2 = self.ic2eq + a2 * self.ic1eq + a3 * v3;
        self.ic1eq = 2.0 * v1 - self.ic1eq;
        self.ic2eq = 2.0 * v2 - self.ic2eq;
        v2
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
                visuals.panel_fill = Color32::from_rgb(0x0c, 0x09, 0x17);
                visuals.override_text_color = Some(LCD_TEXT);
                egui_ctx.set_visuals(visuals);
            },
            move |egui_ctx, setter, _state| {
                egui::CentralPanel::default()
                    .frame(
                        egui::Frame::default()
                            .fill(Color32::from_rgb(0x0c, 0x09, 0x17))
                            .inner_margin(0.0_f32),
                    )
                    .show(egui_ctx, |ui| {
                        let full_rect = ui.max_rect();
                        draw_gba_shell(ui.painter(), full_rect);

                        let bezel_rect = egui::Rect::from_min_max(
                            full_rect.min + egui::vec2(136.0_f32, 16.0_f32),
                            full_rect.min
                                + egui::vec2(
                                    full_rect.width() - 136.0_f32,
                                    full_rect.height() - 16.0_f32,
                                ),
                        );
                        draw_screen_bezel(ui.painter(), bezel_rect);

                        let lcd_rect = egui::Rect::from_min_max(
                            full_rect.min + egui::vec2(146.0_f32, 38.0_f32),
                            full_rect.min
                                + egui::vec2(
                                    full_rect.width() - 146.0_f32,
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

                        ui.allocate_new_ui(
                            egui::UiBuilder::new().max_rect(lcd_rect.shrink(10.0_f32)),
                            |ui| {
                                ui.horizontal(|ui| {
                                    ui.label(
                                        egui::RichText::new("16-SLOT STEREO FX ENGINE")
                                            .font(egui::FontId::monospace(10.0))
                                            .strong()
                                            .color(LCD_TEXT_DIM),
                                    );
                                    ui.with_layout(
                                        egui::Layout::right_to_left(egui::Align::Center),
                                        |ui| {
                                            ui.label(
                                                egui::RichText::new("BATTERY [||||]")
                                                    .font(egui::FontId::monospace(9.0))
                                                    .color(Color32::from_rgb(0x3d, 0xf0, 0x5a)),
                                            );
                                        },
                                    );
                                });
                                ui.add_space(6.0_f32);
                                ui.horizontal_top(|ui| {
                                    let amber = Color32::from_rgb(0xff, 0xb3, 0x47);
                                    card(ui, "AMP", amber, Some(&p.amp.on), setter, |ui| {
                                        knob(ui, &p.amp.gain, setter, amber);
                                        knob(ui, &p.amp.bass, setter, amber);
                                        knob(ui, &p.amp.mid, setter, amber);
                                        knob(ui, &p.amp.treble, setter, amber);
                                        knob(ui, &p.amp.level, setter, amber);
                                    });
                                    let glow = Color32::from_rgb(0xff, 0x9e, 0x6b);
                                    card(ui, "TUBE", glow, Some(&p.tube.on), setter, |ui| {
                                        knob(ui, &p.tube.drive, setter, glow);
                                        knob(ui, &p.tube.bias, setter, glow);
                                        knob(ui, &p.tube.mix, setter, glow);
                                    });
                                    card(
                                        ui,
                                        "DUAL TRIODE",
                                        glow,
                                        Some(&p.triode.on),
                                        setter,
                                        |ui| {
                                            knob(ui, &p.triode.drive, setter, glow);
                                            knob(ui, &p.triode.bias, setter, glow);
                                            knob(ui, &p.triode.tone, setter, glow);
                                        },
                                    );
                                    let orange = Color32::from_rgb(0xff, 0x8a, 0x3d);
                                    card(ui, "DRIVE", orange, Some(&p.drive.on), setter, |ui| {
                                        knob(ui, &p.drive.amount, setter, orange);
                                    });
                                });
                                ui.add_space(6.0_f32);
                                ui.horizontal_top(|ui| {
                                    let lime = Color32::from_rgb(0xb8, 0xf0, 0x5a);
                                    card(ui, "COMP", lime, Some(&p.comp.on), setter, |ui| {
                                        knob(ui, &p.comp.threshold, setter, lime);
                                        knob(ui, &p.comp.ratio, setter, lime);
                                        knob(ui, &p.comp.attack, setter, lime);
                                        knob(ui, &p.comp.release, setter, lime);
                                        knob(ui, &p.comp.makeup, setter, lime);
                                    });
                                    let brown = Color32::from_rgb(0xd9, 0xa0, 0x6a);
                                    card(ui, "TAPE", brown, Some(&p.tape.on), setter, |ui| {
                                        knob(ui, &p.tape.drive, setter, brown);
                                        knob(ui, &p.tape.squash, setter, brown);
                                        knob(ui, &p.tape.age, setter, brown);
                                        knob(ui, &p.tape.mix, setter, brown);
                                    });
                                    let red = Color32::from_rgb(0xff, 0x5a, 0x5f);
                                    card(ui, "CLIPPER", red, Some(&p.clipper.on), setter, |ui| {
                                        knob(ui, &p.clipper.ceiling, setter, red);
                                    });
                                    let cyan = Color32::from_rgb(0x3d, 0xd6, 0xff);
                                    card(ui, "FILTER", cyan, Some(&p.filter.on), setter, |ui| {
                                        knob(ui, &p.filter.cutoff, setter, cyan);
                                        knob(ui, &p.filter.resonance, setter, cyan);
                                    });
                                });
                                ui.add_space(6.0_f32);
                                ui.horizontal_top(|ui| {
                                    let yellow = Color32::from_rgb(0xf5, 0xd0, 0x42);
                                    card(
                                        ui,
                                        "GRANULIZER",
                                        yellow,
                                        Some(&p.grain.on),
                                        setter,
                                        |ui| {
                                            knob(ui, &p.grain.size, setter, yellow);
                                            knob(ui, &p.grain.density, setter, yellow);
                                            knob(ui, &p.grain.spray, setter, yellow);
                                            knob(ui, &p.grain.pitch, setter, yellow);
                                            knob(ui, &p.grain.mix, setter, yellow);
                                        },
                                    );
                                    let pink = Color32::from_rgb(0xff, 0x6e, 0xc7);
                                    card(
                                        ui,
                                        "BEAT REPEAT",
                                        pink,
                                        Some(&p.repeat.on),
                                        setter,
                                        |ui| {
                                            knob(ui, &p.repeat.division, setter, pink);
                                            knob(ui, &p.repeat.mix, setter, pink);
                                        },
                                    );
                                    let teal = Color32::from_rgb(0x4d, 0xe8, 0xc8);
                                    card(ui, "DOUBLER", teal, Some(&p.doubler.on), setter, |ui| {
                                        knob(ui, &p.doubler.time, setter, teal);
                                        knob(ui, &p.doubler.depth, setter, teal);
                                        knob(ui, &p.doubler.width, setter, teal);
                                        knob(ui, &p.doubler.mix, setter, teal);
                                    });
                                    let green = Color32::from_rgb(0x5d, 0xe0, 0x8a);
                                    card(ui, "OUTPUT", green, None, setter, |ui| {
                                        knob(ui, &p.output, setter, green);
                                    });
                                });
                                ui.add_space(6.0_f32);
                                ui.horizontal_top(|ui| {
                                    let violet = Color32::from_rgb(0xb0, 0x7c, 0xff);
                                    card(ui, "SLAP", violet, Some(&p.slap.on), setter, |ui| {
                                        knob(ui, &p.slap.time, setter, violet);
                                        knob(ui, &p.slap.feedback, setter, violet);
                                        knob(ui, &p.slap.tone, setter, violet);
                                        knob(ui, &p.slap.mix, setter, violet);
                                    });
                                    card(ui, "DELAY", violet, Some(&p.delay.on), setter, |ui| {
                                        knob(ui, &p.delay.time, setter, violet);
                                        knob(ui, &p.delay.feedback, setter, violet);
                                        knob(ui, &p.delay.mix, setter, violet);
                                    });
                                    let ice = Color32::from_rgb(0xa8, 0xe6, 0xff);
                                    card(ui, "GATED VERB", ice, Some(&p.gated.on), setter, |ui| {
                                        knob(ui, &p.gated.size, setter, ice);
                                        knob(ui, &p.gated.threshold, setter, ice);
                                        knob(ui, &p.gated.hold, setter, ice);
                                        knob(ui, &p.gated.mix, setter, ice);
                                    });
                                    card(ui, "SHIMMER", ice, Some(&p.shimmer.on), setter, |ui| {
                                        knob(ui, &p.shimmer.decay, setter, ice);
                                        knob(ui, &p.shimmer.amount, setter, ice);
                                        knob(ui, &p.shimmer.mix, setter, ice);
                                    });
                                });
                            },
                        );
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
        self.shimmer = fx::Shimmer::new(self.sample_rate);
        self.doubler = fx::Doubler::new(self.sample_rate);
        self.slap = fx::Slap::new(self.sample_rate);
        self.gated = fx::GatedReverb::new(self.sample_rate);
        self.tape.set_head_bump(self.sample_rate);
        self.ramps = Ramps::new(self.sample_rate);
        true
    }

    fn reset(&mut self) {
        self.svf = [Svf::default(); 2];
        self.delay_buf.iter_mut().for_each(|buf| buf.fill(0.0));
        self.write_pos = 0;
        self.granulizer.reset();
        self.repeater.reset();
        self.shimmer.reset();
        self.drive_aa = [fx::Adaa::default(); 2];
        self.clip_aa = [fx::Adaa::default(); 2];
        self.shimmer_dirty = false;
        self.amp.reset();
        self.tube.reset();
        self.triode.reset();
        self.comp.reset();
        self.tape.reset();
        self.tape.set_head_bump(self.sample_rate);
        self.doubler.reset();
        self.slap.reset();
        self.gated.reset();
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
        self.amp.set_tone(
            &color::AmpSettings {
                bass_db: p.amp.bass.value(),
                mid_db: p.amp.mid.value(),
                treble_db: p.amp.treble.value(),
            },
            sr,
        );
        let comp_attack = fx::time_coef(p.comp.attack.value(), sr);
        let comp_release = fx::time_coef(p.comp.release.value(), sr);
        let gate_hold = (p.gated.hold.value() / 1000.0 * sr) as usize;

        for mut frame in buffer.iter_samples() {
            let drive_gain = p.drive.amount.smoothed.next();
            let ceiling = p.clipper.ceiling.smoothed.next();
            let cutoff = p.filter.cutoff.smoothed.next();
            let q = p.filter.resonance.smoothed.next();
            let grain_mix = p.grain.mix.smoothed.next();
            let repeat_mix = p.repeat.mix.smoothed.next();
            let delay_time = p.delay.time.smoothed.next();
            let feedback = p.delay.feedback.smoothed.next();
            let mix = p.delay.mix.smoothed.next();
            let shimmer_decay = p.shimmer.decay.smoothed.next();
            let shimmer_amount = p.shimmer.amount.smoothed.next();
            let shimmer_mix = p.shimmer.mix.smoothed.next();
            let out_gain = p.output.smoothed.next();
            let amp_gain = db_to_gain(p.amp.gain.smoothed.next());
            let amp_level = p.amp.level.smoothed.next();
            let tube_drive = db_to_gain(p.tube.drive.smoothed.next());
            let tube_bias = p.tube.bias.smoothed.next();
            let tube_mix = p.tube.mix.smoothed.next();
            let tri_drive = db_to_gain(p.triode.drive.smoothed.next());
            let tri_bias = p.triode.bias.smoothed.next();
            let tri_tone = p.triode.tone.smoothed.next();
            let comp_threshold = p.comp.threshold.smoothed.next();
            let comp_ratio = p.comp.ratio.smoothed.next();
            let comp_makeup = p.comp.makeup.smoothed.next();
            let tape_drive = db_to_gain(p.tape.drive.smoothed.next());
            let tape_squash = p.tape.squash.smoothed.next();
            let tape_age = p.tape.age.smoothed.next();
            let tape_mix = p.tape.mix.smoothed.next();
            let dbl_time = p.doubler.time.smoothed.next();
            let dbl_depth = p.doubler.depth.smoothed.next();
            let dbl_width = p.doubler.width.smoothed.next();
            let dbl_mix = p.doubler.mix.smoothed.next();
            let slap_time = p.slap.time.smoothed.next();
            let slap_feedback = p.slap.feedback.smoothed.next();
            let slap_tone = p.slap.tone.smoothed.next();
            let slap_mix = p.slap.mix.smoothed.next();
            let gate_size = p.gated.size.smoothed.next();
            let gate_threshold = db_to_gain(p.gated.threshold.smoothed.next());
            let gate_mix = p.gated.mix.smoothed.next();

            let drive_on = self.ramps.drive.next(p.drive.on.value());
            let clip_on = self.ramps.clip.next(p.clipper.on.value());
            let filter_on = self.ramps.filter.next(p.filter.on.value());
            let grain_on = self.ramps.grain.next(p.grain.on.value());
            let repeat_on = self.ramps.repeat.next(p.repeat.on.value());
            let delay_on = self.ramps.delay.next(p.delay.on.value());
            let shimmer_on = self.ramps.shimmer.next(p.shimmer.on.value());
            let amp_on = self.ramps.amp.next(p.amp.on.value());
            let tube_on = self.ramps.tube.next(p.tube.on.value());
            let triode_on = self.ramps.triode.next(p.triode.on.value());
            let comp_on = self.ramps.comp.next(p.comp.on.value());
            let tape_on = self.ramps.tape.next(p.tape.on.value());
            let doubler_on = self.ramps.doubler.next(p.doubler.on.value());
            let slap_on = self.ramps.slap.next(p.slap.on.value());
            let gated_on = self.ramps.gated.next(p.gated.on.value());

            let delay_samples = (delay_time / 1000.0 * sr).clamp(1.0, (delay_len - 2) as f32);
            let read_pos = (self.write_pos as f32 - delay_samples).rem_euclid(delay_len as f32);

            let mut x: fx::Frame = [0.0; 2];
            for (ch, sample) in frame.iter_mut().enumerate() {
                x[ch] = *sample;
            }

            // Bypassed modules are skipped entirely; while fading they crossfade dry/wet
            if amp_on > 0.0 {
                let dry = x;
                self.amp.process(&mut x, amp_gain, amp_level);
                blend(&mut x, dry, amp_on);
            }
            if tube_on > 0.0 {
                self.tube
                    .process(&mut x, tube_drive, tube_bias, tube_mix * tube_on);
            }
            if triode_on > 0.0 {
                let dry = x;
                self.triode
                    .process(&mut x, tri_drive, tri_bias, tri_tone, sr);
                blend(&mut x, dry, triode_on);
            }
            for ch in 0..2 {
                if drive_on > 0.0 {
                    let wet = self.drive_aa[ch].tanh(x[ch] * drive_gain);
                    x[ch] += (wet - x[ch]) * drive_on;
                }
            }
            if comp_on > 0.0 {
                let dry = x;
                self.comp.process(
                    &mut x,
                    comp_threshold,
                    comp_ratio,
                    comp_attack,
                    comp_release,
                    comp_makeup,
                );
                blend(&mut x, dry, comp_on);
            }
            if tape_on > 0.0 {
                self.tape.process(
                    &mut x,
                    tape_drive,
                    tape_squash,
                    tape_age,
                    tape_mix * tape_on,
                    sr,
                );
            }
            for ch in 0..2 {
                if clip_on > 0.0 {
                    let wet = self.clip_aa[ch].hard_clip(x[ch], ceiling);
                    x[ch] += (wet - x[ch]) * clip_on;
                }
                if filter_on > 0.0 {
                    let wet = self.svf[ch].lowpass(x[ch], cutoff, q, sr);
                    x[ch] += (wet - x[ch]) * filter_on;
                }
            }
            self.granulizer.process(
                &mut x,
                grain_size,
                p.grain.density.value(),
                grain_spray,
                grain_rate,
                grain_mix * grain_on,
                sr,
                grain_on > 0.0,
            );
            self.repeater
                .process(&mut x, repeat_on > 0.0, slice, repeat_mix * repeat_on);
            if doubler_on > 0.0 {
                self.doubler.process(
                    &mut x,
                    dbl_time,
                    dbl_depth,
                    dbl_width,
                    dbl_mix * doubler_on,
                    sr,
                );
            }
            if slap_on > 0.0 {
                self.slap.process(
                    &mut x,
                    slap_time,
                    slap_feedback,
                    slap_tone,
                    slap_mix * slap_on,
                    sr,
                );
            }
            for ch in 0..2 {
                let buf = &mut self.delay_buf[ch];
                if delay_on > 0.0 {
                    let wet = fx::read_lerp(buf, read_pos);
                    buf[self.write_pos] = x[ch] + wet * feedback;
                    x[ch] += (wet - x[ch]) * mix * delay_on;
                } else {
                    // Write silence while off so re-enabling doesn't replay a stale tail
                    buf[self.write_pos] = 0.0;
                }
            }
            if gated_on > 0.0 {
                self.gated.process(
                    &mut x,
                    gate_size,
                    gate_threshold,
                    gate_hold,
                    gate_mix * gated_on,
                    sr,
                );
            }
            if shimmer_on > 0.0 {
                self.shimmer.process(
                    &mut x,
                    shimmer_decay,
                    shimmer_amount,
                    shimmer_mix * shimmer_on,
                );
                self.shimmer_dirty = true;
            } else if self.shimmer_dirty {
                self.shimmer.reset();
                self.shimmer_dirty = false;
            }

            for (ch, sample) in frame.iter_mut().enumerate() {
                *sample = x[ch] * out_gain;
            }
            self.write_pos = (self.write_pos + 1) % delay_len;
        }

        // Feedback effects ring on after the input stops, so keep the host from suspending us
        if p.delay.on.value() || p.shimmer.on.value() || p.slap.on.value() || p.gated.on.value() {
            ProcessStatus::KeepAlive
        } else {
            ProcessStatus::Normal
        }
    }
}

fn db_to_gain(db: f32) -> f32 {
    util::db_to_gain(db)
}

/// Crossfades a processed frame back toward `dry` (module bypass fades).
fn blend(x: &mut fx::Frame, dry: fx::Frame, amount: f32) {
    for ch in 0..2 {
        x[ch] = dry[ch] + (x[ch] - dry[ch]) * amount;
    }
}

impl ClapPlugin for MultiFxRack {
    const CLAP_ID: &'static str = "com.sungha.multi-fx-rack";
    const CLAP_DESCRIPTION: Option<&'static str> =
        Some("16-slot channel strip: amp, tube, triode, drive, comp, tape, clipper, filter, granulizer, beat repeat, doubler, slap, delay, gated reverb, shimmer");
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
}
