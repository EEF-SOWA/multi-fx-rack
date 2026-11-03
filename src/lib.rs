use nih_plug::prelude::*;
use nih_plug_egui::{create_egui_editor, egui, widgets, EguiState};
use std::f32::consts::PI;
use std::sync::Arc;

const MAX_DELAY_SECONDS: f32 = 2.0;

/// Serial chain: Drive -> Filter -> Delay -> Output.
struct MultiFxRack {
    params: Arc<RackParams>,
    sample_rate: f32,
    svf: [Svf; 2],
    delay_buf: [Vec<f32>; 2],
    write_pos: usize,
}

#[derive(Params)]
struct RackParams {
    #[persist = "editor-state"]
    editor_state: Arc<EguiState>,
    #[nested(group = "Drive")]
    drive: DriveParams,
    #[nested(group = "Filter")]
    filter: FilterParams,
    #[nested(group = "Delay")]
    delay: DelayParams,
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
            editor_state: EguiState::from_size(320, 420),
            drive: DriveParams {
                on: BoolParam::new("Drive On", true),
                amount: gain_param("Drive", 0.0, 36.0),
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
                mix: FloatParam::new("Mix", 0.3, FloatRange::Linear { min: 0.0, max: 1.0 })
                    .with_smoother(SmoothingStyle::Linear(20.0))
                    .with_unit(" %")
                    .with_value_to_string(formatters::v2s_f32_percentage(0))
                    .with_string_to_value(formatters::s2v_f32_percentage()),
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
        }
    }
}

fn toggle(ui: &mut egui::Ui, param: &BoolParam, setter: &ParamSetter) {
    let mut on = param.value();
    if ui.checkbox(&mut on, param.name()).changed() {
        setter.begin_set_parameter(param);
        setter.set_parameter(param, on);
        setter.end_set_parameter(param);
    }
}

fn slider(ui: &mut egui::Ui, param: &FloatParam, setter: &ParamSetter) {
    ui.horizontal(|ui| {
        ui.add(widgets::ParamSlider::for_param(param, setter));
        ui.label(param.name());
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
            |_, _| {},
            move |egui_ctx, setter, _state| {
                egui::CentralPanel::default().show(egui_ctx, |ui| {
                    ui.heading("Multi FX Rack");
                    ui.separator();
                    toggle(ui, &p.drive.on, setter);
                    slider(ui, &p.drive.amount, setter);
                    ui.separator();
                    toggle(ui, &p.filter.on, setter);
                    slider(ui, &p.filter.cutoff, setter);
                    slider(ui, &p.filter.resonance, setter);
                    ui.separator();
                    toggle(ui, &p.delay.on, setter);
                    slider(ui, &p.delay.time, setter);
                    slider(ui, &p.delay.feedback, setter);
                    slider(ui, &p.delay.mix, setter);
                    ui.separator();
                    slider(ui, &p.output, setter);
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
        true
    }

    fn reset(&mut self) {
        self.svf = [Svf::default(); 2];
        self.delay_buf.iter_mut().for_each(|buf| buf.fill(0.0));
        self.write_pos = 0;
    }

    fn process(
        &mut self,
        buffer: &mut Buffer,
        _aux: &mut AuxiliaryBuffers,
        _context: &mut impl ProcessContext<Self>,
    ) -> ProcessStatus {
        let p = &self.params;
        let sr = self.sample_rate;
        let delay_len = self.delay_buf[0].len();

        for frame in buffer.iter_samples() {
            let drive_gain = p.drive.amount.smoothed.next();
            let cutoff = p.filter.cutoff.smoothed.next();
            let q = p.filter.resonance.smoothed.next();
            let feedback = p.delay.feedback.smoothed.next();
            let mix = p.delay.mix.smoothed.next();
            let out_gain = p.output.smoothed.next();

            let delay_samples = ((p.delay.time.value() / 1000.0 * sr) as usize).clamp(1, delay_len - 1);
            let read_pos = (self.write_pos + delay_len - delay_samples) % delay_len;

            for (ch, sample) in frame.into_iter().enumerate() {
                let mut x = *sample;
                if p.drive.on.value() {
                    x = drive(x, drive_gain);
                }
                if p.filter.on.value() {
                    x = self.svf[ch].lowpass(x, cutoff, q, sr);
                }
                let buf = &mut self.delay_buf[ch];
                let wet = buf[read_pos];
                // Write silence while off so re-enabling doesn't replay a stale tail
                buf[self.write_pos] = if p.delay.on.value() { x + wet * feedback } else { 0.0 };
                if p.delay.on.value() {
                    x += (wet - x) * mix;
                }
                *sample = x * out_gain;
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
