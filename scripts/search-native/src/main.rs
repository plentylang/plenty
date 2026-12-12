//! CPU inference for the pinned BGE model. Plenty owns indexing and ranking.
use ort::{session::Session, value::Tensor};
use std::{env, io, path::Path};
use tokenizers::{PaddingParams, Tokenizer};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

fn embed(cache: &Path, texts: &[String]) -> Result<Vec<Vec<f32>>> {
    let mut tokenizer = Tokenizer::from_file(cache.join("tokenizer.json"))?;
    tokenizer.with_truncation(None)?;
    tokenizer.with_padding(Some(PaddingParams::default()));
    ort::init_from(cache.join("libonnxruntime.so.1.32.0").display())
        .with_telemetry(false)
        .commit()?;
    let mut session = Session::builder()?
        .with_intra_threads(2)?
        .commit_from_file(cache.join("model_optimized.onnx"))?;
    let mut vectors = Vec::with_capacity(texts.len());
    for batch in texts.chunks(32) {
        let tokens = tokenizer.encode_batch(batch.to_vec(), true)?;
        let width = tokens[0].len();
        if width > 512 {
            return Err("input exceeds the model's 512-token limit".into());
        }
        let tensor = |field: fn(&tokenizers::Encoding) -> &[u32]| {
            let data: Vec<i64> = tokens
                .iter()
                .flat_map(field)
                .copied()
                .map(i64::from)
                .collect();
            Tensor::from_array(([batch.len(), width], data))
        };
        let outputs = session.run(ort::inputs![
            "input_ids" => tensor(tokenizers::Encoding::get_ids)?,
            "attention_mask" => tensor(tokenizers::Encoding::get_attention_mask)?,
            "token_type_ids" => tensor(tokenizers::Encoding::get_type_ids)?,
        ])?;
        let (shape, values) = outputs[0].try_extract_tensor::<f32>()?;
        if **shape != [batch.len() as i64, width as i64, 384] {
            return Err(format!("unexpected model output {shape:?}").into());
        }
        // FastEmbed's BGE policy is L2-normalized CLS for both passages and queries.
        for row in values.chunks_exact(width * 384) {
            let cls = &row[..384];
            let norm = cls.iter().map(|x| x * x).sum::<f32>().sqrt();
            if norm == 0.0 || !norm.is_finite() {
                return Err("invalid embedding".into());
            }
            vectors.push(cls.iter().map(|x| x / norm).collect());
        }
    }
    Ok(vectors)
}

fn main() -> Result<()> {
    let args: Vec<_> = env::args().skip(1).collect();
    let [action, model, kind, cache] = args.as_slice() else {
        return Err("expected embed MODEL document|query CACHE".into());
    };
    if action != "embed" || !matches!(kind.as_str(), "document" | "query")
        || model != "bge-small-en-v1.5:aa8f8b060edb00e03bfdd08813a2949946c8ba55:fastembed-0.9.0:chars400-overlap64-v1" {
        return Err("unsupported inference request".into());
    }
    let texts: Vec<String> = serde_json::from_reader(io::stdin().lock())?;
    serde_json::to_writer(io::stdout().lock(), &embed(Path::new(cache), &texts)?)?;
    Ok(())
}
