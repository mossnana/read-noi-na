use crate::g2p::{self, Lexicon};
use anyhow::Result;
use ort::environment::Environment;
use ort::ep::CPU;
use ort::session::Session;
use ort::session::builder::{AutoDevicePolicy, GraphOptimizationLevel};
use ort::value::Tensor;
use std::sync::Arc;

pub const SAMPLE_RATE: u32 = 24_000;
const MAX_SOUNDS: usize = 260;
const SPACE: u8 = 16;
const FRAME: usize = 240;
const MARGIN_FRAMES: usize = 4;
const FADE: usize = 192;
static MODEL: &[u8] = include_bytes!("../assets/model.onnx");

#[derive(Default)]
pub struct Speech {
    pub samples: Vec<f32>,
    pub unknown: Vec<String>,
}

pub trait Voice {
    fn speak(&mut self, text: &str) -> Result<Speech>;
}

pub struct ThaiVoice {
    session: Session,
    lexicon: Arc<Lexicon>,
    speed: f32,
}

impl ThaiVoice {
    pub fn new(environment: &Environment, lexicon: Arc<Lexicon>, speed: f32) -> Result<Self> {
        let session = Session::builder(environment)?
            .with_auto_device(AutoDevicePolicy::PreferCPU)
            .map_err(ort::Error::<()>::from)?
            .with_execution_providers([CPU::default().with_arena_allocator(false).build()])
            .map_err(ort::Error::<()>::from)?
            .with_optimization_level(GraphOptimizationLevel::All)
            .map_err(ort::Error::<()>::from)?
            .with_intra_threads(1)
            .map_err(ort::Error::<()>::from)?
            .with_inter_threads(1)
            .map_err(ort::Error::<()>::from)?
            .with_intra_op_spinning(false)
            .map_err(ort::Error::<()>::from)?
            .commit_from_memory(MODEL)?;
        Ok(Self {
            session,
            lexicon,
            speed,
        })
    }

    fn infer(&mut self, sounds: &[u8]) -> Result<Vec<f32>> {
        let mut ids = Vec::with_capacity(sounds.len() + 2);
        ids.push(0i64);
        ids.extend(sounds.iter().map(|id| i64::from(*id)));
        ids.push(0);
        let shape = [1usize, ids.len()];
        let outputs = self.session.run(ort::inputs! {
            "input_ids" => Tensor::from_array((shape, ids))?,
            "speed" => Tensor::from_array(([1usize], vec![self.speed]))?,
        })?;
        let (_, samples) = outputs[0].try_extract_tensor::<f32>()?;
        Ok(samples.to_vec())
    }
}

impl Voice for ThaiVoice {
    fn speak(&mut self, text: &str) -> Result<Speech> {
        let words = self.lexicon.words(text);
        let sounds = g2p::join(&words);
        let mut speech = Speech::default();
        for part in parts(&sounds) {
            speech.samples.extend(trim(self.infer(part)?));
        }
        speech.unknown = words
            .into_iter()
            .filter(|word| !word.known)
            .map(|word| word.text)
            .collect();
        Ok(speech)
    }
}

fn parts(sounds: &[u8]) -> Vec<&[u8]> {
    let mut parts = Vec::new();
    let mut rest = sounds;
    while rest.len() > MAX_SOUNDS {
        let at = rest[..MAX_SOUNDS]
            .iter()
            .rposition(|id| *id == SPACE)
            .filter(|at| *at > 0)
            .unwrap_or(MAX_SOUNDS);
        parts.push(&rest[..at]);
        rest = &rest[at..];
        rest = rest.strip_prefix(&[SPACE]).unwrap_or(rest);
    }
    if !rest.is_empty() {
        parts.push(rest);
    }
    parts
}

fn trim(samples: Vec<f32>) -> Vec<f32> {
    let energy: Vec<f32> = samples
        .chunks(FRAME)
        .map(|frame| (frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32).sqrt())
        .collect();
    let floor = energy.iter().copied().fold(0.0, f32::max) * 0.08;
    let Some(first) = energy.iter().position(|e| *e > floor) else {
        return Vec::new();
    };
    let last = energy.iter().rposition(|e| *e > floor).unwrap_or(first);
    let start = first.saturating_sub(MARGIN_FRAMES) * FRAME;
    let end = ((last + 1 + MARGIN_FRAMES) * FRAME).min(samples.len());
    let mut kept = samples[start..end].to_vec();
    let fade = FADE.min(kept.len() / 2);
    let length = kept.len();
    for at in 0..fade {
        let gain = at as f32 / fade as f32;
        kept[at] *= gain;
        kept[length - 1 - at] *= gain;
    }
    kept
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_long_input_at_spaces() {
        let sounds: Vec<u8> = (0..1400)
            .map(|i| if i % 7 == 6 { SPACE } else { 50 })
            .collect();
        let pieces = parts(&sounds);
        assert!(
            pieces
                .iter()
                .all(|p| p.len() <= MAX_SOUNDS && p[0] != SPACE)
        );
        let spoken: usize = pieces
            .iter()
            .flat_map(|p| p.iter())
            .filter(|id| **id == 50)
            .count();
        assert_eq!(spoken, 1200);
        assert!(parts(&[]).is_empty());
        assert_eq!(parts(&[50; MAX_SOUNDS * 2 + 1]).len(), 3);
    }

    #[test]
    fn trims_silence_and_fades_edges() {
        let mut samples = vec![0.0; 4800];
        samples.extend((0..4800).map(|i| (i as f32 * 0.1).sin()));
        samples.extend(vec![0.0; 4800]);
        let kept = trim(samples);
        assert!(kept.len() < 4800 + 2 * FRAME * (MARGIN_FRAMES + 1));
        assert_eq!(kept[0], 0.0);
        assert_eq!(*kept.last().unwrap(), 0.0);
        assert!(trim(vec![0.0; 1000]).is_empty());
    }
}
