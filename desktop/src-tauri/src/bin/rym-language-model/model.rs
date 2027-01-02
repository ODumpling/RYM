//! Loads one model and writes answers with it.

use std::ffi::{CStr, c_char, c_void};
use std::fs::File;
use std::io::Read;
use std::num::NonZeroU32;
use std::path::Path;
use std::sync::Mutex;

use llama_cpp_2::context::LlamaContext;
use llama_cpp_2::context::params::LlamaContextParams;
use llama_cpp_2::gguf::GgufContext;
use llama_cpp_2::llama_backend::LlamaBackend;
use llama_cpp_2::llama_batch::LlamaBatch;
use llama_cpp_2::model::LlamaModel;
use llama_cpp_2::model::params::LlamaModelParams;
use llama_cpp_2::sampling::LlamaSampler;
use llama_cpp_2::token::LlamaToken;
use llama_cpp_2::token_type::LlamaTokenAttr;
use llama_cpp_2::{LlamaBackendDeviceType, list_llama_ggml_backend_devices};

use crate::protocol::{Message, Problem, Role};
use crate::template::{self, Part, Template};

/// Tokens for the prompt and the answer together. More would take more memory from the start.
const CONTEXT: u32 = 8192;

/// Tokens at a time. A cancellation waits for one batch.
const BATCH: usize = 512;

/// Rough, for what the runtime needs besides the file.
const OVERHEAD: u64 = 1 << 30;

pub struct Model {
    context: LlamaContext<'static>,
    model: &'static LlamaModel,
    template: Template,
}

impl Model {
    /// The model stays until the process ends.
    pub fn load(path: &Path) -> Result<Self, Problem> {
        let backend = inspect(path)?;
        let params = LlamaModelParams::default().with_n_gpu_layers(u32::MAX >> 1);
        let model = LlamaModel::load_from_file(&backend, path, &params).map_err(|_| cause())?;
        let model: &'static LlamaModel = Box::leak(Box::new(model));
        let own = model.chat_template(None).ok();
        let source = match &own {
            Some(own) => own.to_str().ok(),
            None => {
                let name = model.meta_val_str("general.name");
                name.ok().and_then(|name| template::known(&name))
            }
        };
        let source = source.ok_or(Problem::NotChat)?;
        let vocab = model.vocab();
        let name = |token| {
            let name = vocab.text(token).unwrap_or_default();
            name.to_string_lossy().into_owned()
        };
        let template = Template::new(source, name(vocab.bos()), name(vocab.eos()))
            .map_err(|_| Problem::NotChat)?;
        let params = LlamaContextParams::default()
            .with_n_ctx(NonZeroU32::new(CONTEXT.min(model.n_ctx_train())))
            .with_n_batch(BATCH as u32)
            .with_n_ubatch(BATCH as u32);
        let context = model.new_context(&backend, params).map_err(|_| cause())?;
        let mut model = Self {
            context,
            model,
            template,
        };
        // Shows that it works, and compiles the GPU code.
        let hello = Message {
            role: Role::User,
            content: "Hello".into(),
        };
        match model.generate(&[hello], 1, || false) {
            Ok(_) | Err(Problem::Endless) => Ok(model),
            Err(problem) => Err(problem),
        }
    }

    /// The most tokens that an answer to `messages` can have, 0 if they do not fit.
    pub fn room(&self, messages: &[Message]) -> Result<u32, Problem> {
        let prompt = self.tokenize(messages)?.len();
        Ok(self.context.n_ctx().saturating_sub(prompt as u32))
    }

    fn tokenize(&self, messages: &[Message]) -> Result<Vec<LlamaToken>, Problem> {
        let vocab = self.model.vocab();
        let mut prompt = Vec::new();
        for part in self
            .template
            .render(messages)
            .map_err(|_| Problem::NotChat)?
        {
            match part {
                Part::Template(text) => {
                    vocab.tokenize_into(text.as_bytes(), &mut prompt, false, true)
                }
                Part::Content(text) => {
                    let mut tokens = Vec::new();
                    vocab.tokenize_into(text.as_bytes(), &mut tokens, false, false);
                    for token in tokens {
                        // The tokenizer still finds some that structure a chat, such as `<|channel>`.
                        // In two parts, it is the same text without that meaning.
                        if vocab.attr(token).contains(LlamaTokenAttr::UserDefined) {
                            let text = vocab.token_to_piece(token, true, None);
                            let text = String::from_utf8_lossy(&text);
                            let second =
                                text.char_indices().nth(1).map_or(text.len(), |(at, _)| at);
                            for part in [&text[..second], &text[second..]] {
                                vocab.tokenize_into(part.as_bytes(), &mut prompt, false, false);
                            }
                        } else {
                            prompt.push(token);
                        }
                    }
                }
            }
        }
        if vocab.should_add_bos() && prompt.first() != Some(&vocab.bos()) {
            prompt.insert(0, vocab.bos());
        }
        Ok(prompt)
    }

    /// Writes the answer to `messages`, the same one each time.
    pub fn generate(
        &mut self,
        messages: &[Message],
        max_tokens: u32,
        cancelled: impl Fn() -> bool,
    ) -> Result<String, Problem> {
        let vocab = self.model.vocab();
        let prompt = self.tokenize(messages)?;
        let room = (self.context.n_ctx() as usize).saturating_sub(prompt.len());
        if room == 0 {
            return Err(Problem::TooLong);
        }

        // Nothing of the last text may reach this one.
        self.context.clear_kv_cache();
        let mut position = 0;
        for tokens in prompt.chunks(BATCH) {
            if cancelled() {
                return Err(Problem::Cancelled);
            }
            self.read(tokens, &mut position)?;
        }

        let mut sampler = LlamaSampler::greedy();
        let mut answer = Vec::new();
        for _ in 0..room.min(max_tokens as usize) {
            let token = sampler.sample(&self.context, -1);
            if vocab.is_eog(token) {
                let answer = String::from_utf8_lossy(&answer);
                return Ok(answer.trim().to_owned());
            }
            if cancelled() {
                return Err(Problem::Cancelled);
            }
            answer.extend(vocab.token_to_piece(token, false, None));
            self.read(&[token], &mut position)?;
        }
        Err(if room < max_tokens as usize {
            Problem::TooLong
        } else {
            Problem::Endless
        })
    }

    fn read(&mut self, tokens: &[LlamaToken], position: &mut i32) -> Result<(), Problem> {
        let mut batch = LlamaBatch::new(tokens.len(), 1);
        for (index, token) in tokens.iter().enumerate() {
            let last = index + 1 == tokens.len();
            batch
                .add(*token, *position, &[0], last)
                .map_err(|_| Problem::Failed)?;
            *position += 1;
        }
        self.context.decode(&mut batch).map_err(|_| cause())
    }
}

/// Finds out whether the file can be loaded, without its weights.
pub fn check(path: &Path) -> Result<(), Problem> {
    let backend = inspect(path)?;
    let params = LlamaModelParams::default().with_vocab_only(true);
    match LlamaModel::load_from_file(&backend, path, &params) {
        Ok(_) => Ok(()),
        Err(_) => Err(cause()),
    }
}

/// Finds the usual mistakes before the runtime allocates anything.
fn inspect(path: &Path) -> Result<LlamaBackend, Problem> {
    let mut magic = [0; 4];
    let mut file = File::open(path).map_err(|_| Problem::Unreadable)?;
    file.read_exact(&mut magic).map_err(|_| Problem::NotGguf)?;
    if &magic != b"GGUF" {
        return Err(Problem::NotGguf);
    }
    let header = GgufContext::from_file(path).ok_or(Problem::Damaged)?;
    if header.find_key("tokenizer.chat_template") < 0 {
        let name = header.find_key("general.name");
        let is_text = name >= 0 && header.kv_type(name) == llama_cpp_sys_2::GGUF_TYPE_STRING;
        let name = is_text.then(|| header.val_str(name)).flatten();
        if name.and_then(template::known).is_none() {
            return Err(Problem::NotChat);
        }
    }

    unsafe { llama_cpp_sys_2::llama_log_set(Some(note), std::ptr::null_mut()) };
    let backend = LlamaBackend::init().map_err(|_| Problem::Failed)?;
    let needed = path.metadata().map_or(0, |file| file.len()) + OVERHEAD;
    let limit = list_llama_ggml_backend_devices()
        .into_iter()
        .find(|device| device.device_type != LlamaBackendDeviceType::Cpu)
        .map_or(u64::MAX, |device| device.memory_total as u64);
    if needed > limit {
        return Err(Problem::TooLarge { needed, limit });
    }
    Ok(backend)
}

/// The errors of the runtime, which only reach its log. It logs no prompt.
static ERRORS: Mutex<String> = Mutex::new(String::new());

unsafe extern "C" fn note(
    level: llama_cpp_sys_2::ggml_log_level,
    text: *const c_char,
    _: *mut c_void,
) {
    if level == llama_cpp_sys_2::GGML_LOG_LEVEL_ERROR {
        let text = unsafe { CStr::from_ptr(text) };
        ERRORS.lock().unwrap().push_str(&text.to_string_lossy());
    }
}

/// Why the runtime failed, as far as it says.
fn cause() -> Problem {
    let errors = std::mem::take(&mut *ERRORS.lock().unwrap());
    let has = |words: &[&str]| words.iter().any(|word| errors.contains(word));
    if let Some((_, rest)) = errors.split_once("unknown model architecture: '") {
        Problem::Unsupported(rest.split('\'').next().unwrap_or_default().into())
    } else if has(&[
        "OutOfMemory",
        "Insufficient Memory",
        "failed to allocate",
        "unable to allocate",
    ]) {
        Problem::OutOfMemory
    } else if has(&[
        "corrupted or incomplete",
        "missing tensor",
        "wrong shape",
        "invalid",
    ]) {
        Problem::Damaged
    } else {
        Problem::Failed
    }
}
