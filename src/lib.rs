use nih_plug::prelude::*;
use nih_plug_egui::egui::Color32;
use nih_plug_egui::{create_egui_editor, egui, EguiState};
use std::f32::consts::PI;
use std::sync::Arc;

mod fx;

const MAX_DELAY_SECONDS: f32 = 2.0;
/// History length for the granulizer and beat repeater (covers 1/4 note down to 30 BPM).
const MAX_HISTORY_SECONDS: f32 = 2.0;

/// Serial chain: Drive -> Clipper -> Filter -> Granulizer -> Beat Repeat -> Delay -> Shimmer -> Output.
struct MultiFxRack {
    params: Arc<RackParams>,
    sample_rate: f32,
    svf: [Svf; 2],
    delay_buf: [Vec<f32>; 2],
    write_pos: usize,
    granulizer: fx::Granulizer,
    repeater: fx::Repeater,
    shimmer: fx::Shimmer,
}

#[derive(Params)]
struct RackParams {
    #[persist = "editor-state"]
    editor_state: Arc<EguiState>,
    #[nested(group = "Drive")]
    drive: DriveParams,
    #[nested(group = "Clipper")]
    clipper: ClipperParams,
    #[nested(group = "Filter")]
    filter: FilterParams,
    #[nested(group = "Granulizer")]
    grain: GrainParams,
    #[nested(group = "Beat Repeat")]
    repeat: RepeatParams,
    #[nested(group = "Delay")]
    delay: DelayParams,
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
            editor_state: EguiState::from_size(900, 400),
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
                    FloatRange::Skewed { min: 10.0, max: 200.0, factor: FloatRange::skew_factor(-1.0) },
                )
                .with_unit(" ms")
                .with_value_to_string(formatters::v2s_f32_rounded(0)),
                density: FloatParam::new(
                    "Density",
                    15.0,
                    FloatRange::Skewed { min: 1.0, max: 60.0, factor: FloatRange::skew_factor(-1.0) },
                )
                .with_unit(" /s")
                .with_value_to_string(formatters::v2s_f32_rounded(1)),
                spray: FloatParam::new("Spray", 100.0, FloatRange::Linear { min: 0.0, max: 1000.0 })
                    .with_unit(" ms")
                    .with_value_to_string(formatters::v2s_f32_rounded(0)),
                pitch: FloatParam::new("Pitch", 0.0, FloatRange::Linear { min: -12.0, max: 12.0 })
                    .with_step_size(1.0)
                    .with_unit(" st"),
                mix: percent_param("Mix", 0.5),
            },
            repeat: RepeatParams {
                on: BoolParam::new("Repeat On", false),
                division: EnumParam::new("Division", Division::Sixteenth),
                mix: percent_param("Mix", 1.0),
            },
            delay: DelayParams {
                on: BoolParam::new("Delay On", false),
                // No smoother: smoothing the read position would pitch-shift the tail
                time: FloatParam::new(
                    "Time",
                    350.0,
                    FloatRange::Skewed {
                        min: 1.0,
                        max: MAX_DELAY_SECONDS * 1000.0,
                        factor: FloatRange::skew_factor(-1.0),
                    },
                )
                .with_unit(" ms")
                .with_value_to_string(formatters::v2s_f32_rounded(0)),
                feedback: FloatParam::new("Feedback", 0.35, FloatRange::Linear { min: 0.0, max: 0.95 })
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
            repeater: fx::Repeater::new(2),
            shimmer: fx::Shimmer::new(44_100.0),
        }
    }
}

const BG: Color32 = Color32::from_rgb(0x15, 0x17, 0x1c);
const CARD: Color32 = Color32::from_rgb(0x1f, 0x23, 0x2b);
const TRACK: Color32 = Color32::from_rgb(0x34, 0x39, 0x44);
const KNOB_BODY: Color32 = Color32::from_rgb(0x2a, 0x2f, 0x39);

/// One rack module: rounded panel with a title, optional bypass toggle, dimmed while bypassed.
fn card(
    ui: &mut egui::Ui,
    title: &str,
    accent: Color32,
    on: Option<&BoolParam>,
    setter: &ParamSetter,
    add_knobs: impl FnOnce(&mut egui::Ui),
) {
    egui::Frame::default()
        .fill(CARD)
        .corner_radius(10)
        .inner_margin(12)
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(title).strong().color(accent));
                if let Some(param) = on {
                    let mut enabled = param.value();
                    if ui.checkbox(&mut enabled, "").on_hover_text(param.name()).changed() {
                        setter.begin_set_parameter(param);
                        setter.set_parameter(param, enabled);
                        setter.end_set_parameter(param);
                    }
                }
            });
            ui.add_space(6.0);
            if on.is_some_and(|param| !param.value()) {
                ui.multiply_opacity(0.35);
            }
            ui.horizontal(add_knobs);
        });
}

/// Rotary knob: vertical drag to change, double-click to reset.
fn knob<P: Param>(ui: &mut egui::Ui, param: &P, setter: &ParamSetter, accent: Color32) {
    let layout = egui::Layout::top_down(egui::Align::Center);
    ui.allocate_ui_with_layout(egui::vec2(72.0, 100.0), layout, |ui| {
        let (rect, response) =
            ui.allocate_exact_size(egui::vec2(52.0, 52.0), egui::Sense::click_and_drag());

        if response.drag_started() {
            setter.begin_set_parameter(param);
        }
        if response.dragged() {
            let normalized =
                (param.unmodulated_normalized_value() - response.drag_delta().y * 0.005).clamp(0.0, 1.0);
            setter.set_parameter_normalized(param, normalized);
        }
        if response.drag_stopped() {
            setter.end_set_parameter(param);
        }
        if response.double_clicked() {
            setter.begin_set_parameter(param);
            setter.set_parameter(param, param.default_plain_value());
            setter.end_set_parameter(param);
        }

        // 270° sweep from bottom-left to bottom-right (screen y points down)
        let (start, sweep) = (0.75 * PI, 1.5 * PI);
        let center = rect.center();
        let radius = rect.width() / 2.0 - 3.0;
        let arc = |to: f32| -> Vec<egui::Pos2> {
            (0..=32)
                .map(|i| start + (to - start) * i as f32 / 32.0)
                .map(|a| center + radius * egui::vec2(a.cos(), a.sin()))
                .collect()
        };
        let angle = start + sweep * param.unmodulated_normalized_value();
        let painter = ui.painter();
        painter.add(egui::Shape::line(arc(start + sweep), egui::Stroke::new(4.0_f32, TRACK)));
        painter.add(egui::Shape::line(arc(angle), egui::Stroke::new(4.0_f32, accent)));
        painter.circle_filled(center, radius - 7.0, KNOB_BODY);
        let dir = egui::vec2(angle.cos(), angle.sin());
        painter.line_segment(
            [center + dir * (radius - 18.0), center + dir * (radius - 8.0)],
            egui::Stroke::new(2.5_f32, Color32::WHITE),
        );

        ui.label(egui::RichText::new(param.name()).small());
        ui.label(egui::RichText::new(param.to_string()).small().color(Color32::LIGHT_GRAY));
    });
}

fn drive(x: f32, gain: f32) -> f32 {
    (x * gain).tanh()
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
                visuals.panel_fill = BG;
                egui_ctx.set_visuals(visuals);
            },
            move |egui_ctx, setter, _state| {
                egui::CentralPanel::default().show(egui_ctx, |ui| {
                    ui.heading(egui::RichText::new("MULTI FX RACK").strong());
                    ui.add_space(8.0);
                    ui.horizontal_top(|ui| {
                        let orange = Color32::from_rgb(0xff, 0x8a, 0x3d);
                        card(ui, "DRIVE", orange, Some(&p.drive.on), setter, |ui| {
                            knob(ui, &p.drive.amount, setter, orange);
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
                        let yellow = Color32::from_rgb(0xf5, 0xd0, 0x42);
                        card(ui, "GRANULIZER", yellow, Some(&p.grain.on), setter, |ui| {
                            knob(ui, &p.grain.size, setter, yellow);
                            knob(ui, &p.grain.density, setter, yellow);
                            knob(ui, &p.grain.spray, setter, yellow);
                            knob(ui, &p.grain.pitch, setter, yellow);
                            knob(ui, &p.grain.mix, setter, yellow);
                        });
                    });
                    ui.add_space(8.0);
                    ui.horizontal_top(|ui| {
                        let pink = Color32::from_rgb(0xff, 0x6e, 0xc7);
                        card(ui, "BEAT REPEAT", pink, Some(&p.repeat.on), setter, |ui| {
                            knob(ui, &p.repeat.division, setter, pink);
                            knob(ui, &p.repeat.mix, setter, pink);
                        });
                        let violet = Color32::from_rgb(0xb0, 0x7c, 0xff);
                        card(ui, "DELAY", violet, Some(&p.delay.on), setter, |ui| {
                            knob(ui, &p.delay.time, setter, violet);
                            knob(ui, &p.delay.feedback, setter, violet);
                            knob(ui, &p.delay.mix, setter, violet);
                        });
                        let ice = Color32::from_rgb(0xa8, 0xe6, 0xff);
                        card(ui, "SHIMMER", ice, Some(&p.shimmer.on), setter, |ui| {
                            knob(ui, &p.shimmer.decay, setter, ice);
                            knob(ui, &p.shimmer.amount, setter, ice);
                            knob(ui, &p.shimmer.mix, setter, ice);
                        });
                        let green = Color32::from_rgb(0x5d, 0xe0, 0x8a);
                        card(ui, "OUTPUT", green, None, setter, |ui| {
                            knob(ui, &p.output, setter, green);
                        });
                    });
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
        self.repeater = fx::Repeater::new(history);
        self.shimmer = fx::Shimmer::new(self.sample_rate);
        true
    }

    fn reset(&mut self) {
        self.svf = [Svf::default(); 2];
        self.delay_buf.iter_mut().for_each(|buf| buf.fill(0.0));
        self.write_pos = 0;
        self.granulizer.reset();
        self.repeater.reset();
        self.shimmer.reset();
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
        let bpm = context.transport().tempo.unwrap_or(120.0) as f32;
        let slice = (60.0 / bpm * p.repeat.division.value().beats() * sr) as usize;
        let grain_size = (p.grain.size.value() / 1000.0 * sr) as usize;
        let grain_spray = p.grain.spray.value() / 1000.0 * sr;
        let grain_rate = 2f32.powf(p.grain.pitch.value() / 12.0);

        for mut frame in buffer.iter_samples() {
            let drive_gain = p.drive.amount.smoothed.next();
            let ceiling = p.clipper.ceiling.smoothed.next();
            let cutoff = p.filter.cutoff.smoothed.next();
            let q = p.filter.resonance.smoothed.next();
            let grain_mix = p.grain.mix.smoothed.next();
            let repeat_mix = p.repeat.mix.smoothed.next();
            let feedback = p.delay.feedback.smoothed.next();
            let mix = p.delay.mix.smoothed.next();
            let shimmer_decay = p.shimmer.decay.smoothed.next();
            let shimmer_amount = p.shimmer.amount.smoothed.next();
            let shimmer_mix = p.shimmer.mix.smoothed.next();
            let out_gain = p.output.smoothed.next();

            let delay_samples = ((p.delay.time.value() / 1000.0 * sr) as usize).clamp(1, delay_len - 1);
            let read_pos = (self.write_pos + delay_len - delay_samples) % delay_len;

            let mut x: fx::Frame = [0.0; 2];
            for (ch, sample) in frame.iter_mut().enumerate() {
                x[ch] = *sample;
            }

            for ch in 0..2 {
                if p.drive.on.value() {
                    x[ch] = drive(x[ch], drive_gain);
                }
                if p.clipper.on.value() {
                    x[ch] = fx::clip(x[ch], ceiling);
                }
                if p.filter.on.value() {
                    x[ch] = self.svf[ch].lowpass(x[ch], cutoff, q, sr);
                }
            }
            if p.grain.on.value() {
                self.granulizer.process(&mut x, grain_size, p.grain.density.value(), grain_spray, grain_rate, grain_mix, sr);
            }
            // Always runs so the slice history is fresh the moment repeat is switched on
            self.repeater.process(&mut x, p.repeat.on.value(), slice, repeat_mix);
            for ch in 0..2 {
                let buf = &mut self.delay_buf[ch];
                let wet = buf[read_pos];
                // Write silence while off so re-enabling doesn't replay a stale tail
                buf[self.write_pos] = if p.delay.on.value() { x[ch] + wet * feedback } else { 0.0 };
                if p.delay.on.value() {
                    x[ch] += (wet - x[ch]) * mix;
                }
            }
            if p.shimmer.on.value() {
                self.shimmer.process(&mut x, shimmer_decay, shimmer_amount, shimmer_mix);
            }

            for (ch, sample) in frame.iter_mut().enumerate() {
                *sample = x[ch] * out_gain;
            }
            self.write_pos = (self.write_pos + 1) % delay_len;
        }

        ProcessStatus::Normal
    }
}

impl ClapPlugin for MultiFxRack {
    const CLAP_ID: &'static str = "com.sungha.multi-fx-rack";
    const CLAP_DESCRIPTION: Option<&'static str> = Some("Drive, filter and delay in series");
    const CLAP_MANUAL_URL: Option<&'static str> = None;
    const CLAP_SUPPORT_URL: Option<&'static str> = None;
    const CLAP_FEATURES: &'static [ClapFeature] = &[
        ClapFeature::AudioEffect,
        ClapFeature::Stereo,
        ClapFeature::Mono,
        ClapFeature::Distortion,
        ClapFeature::Filter,
        ClapFeature::Delay,
    ];
}

impl Vst3Plugin for MultiFxRack {
    const VST3_CLASS_ID: [u8; 16] = *b"MultiFxRackSungh";
    const VST3_SUBCATEGORIES: &'static [Vst3SubCategory] = &[
        Vst3SubCategory::Fx,
        Vst3SubCategory::Distortion,
        Vst3SubCategory::Filter,
        Vst3SubCategory::Delay,
    ];
}

nih_export_clap!(MultiFxRack);
nih_export_vst3!(MultiFxRack);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn drive_is_bounded_and_silent_at_zero() {
        assert_eq!(drive(0.0, 60.0), 0.0);
        assert!([-10.0, -1.0, 0.5, 10.0].iter().all(|&x| drive(x, 60.0).abs() <= 1.0));
    }

    #[test]
    fn lowpass_passes_dc_and_blocks_nyquist() {
        let mut svf = Svf::default();
        let dc = (0..4000).map(|_| svf.lowpass(1.0, 1000.0, 0.707, 48_000.0)).last().unwrap();
        assert!((dc - 1.0).abs() < 1e-3, "dc = {dc}");

        let mut svf = Svf::default();
        let nyq = (0..4000)
            .map(|i| svf.lowpass(if i % 2 == 0 { 1.0 } else { -1.0 }, 1000.0, 0.707, 48_000.0))
            .skip(3000)
            .fold(0.0f32, |m, y| m.max(y.abs()));
        assert!(nyq < 0.01, "nyquist peak = {nyq}");
    }
}
