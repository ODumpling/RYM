//! Renders messages with the chat template that comes with the model.

use minijinja::syntax::SyntaxConfig;
use minijinja::{Environment, Error, ErrorKind, Value, context};

use crate::protocol::{Message, Role};

/// Stands for the content of one message while the template runs.
const MARK: char = '\u{F8FF}';

/// The one that EM German was trained with. Its files have none.
const EM_GERMAN: &str = "Du bist ein hilfreicher Assistent.{% for message in messages %}\
    {% if message.role == 'user' %}{{ ' USER: ' + message.content + ' ASSISTANT:' }}\
    {% elif message.role == 'assistant' %}{{ ' ' + message.content }}\
    {% else %}{{ raise_exception('no system role') }}{% endif %}{% endfor %}";

/// The template for a model of this name whose file has none.
pub fn known(name: &str) -> Option<&'static str> {
    name.contains("em_german").then_some(EM_GERMAN)
}

/// What ends the reasoning before it starts, for a model whose template cannot turn it off. It comes
/// after the prompt, so the model goes on with the answer. Only for templates of models that always
/// reason: others can name `</think>` too, and get worse with it.
fn no_reasoning(source: &str, prompt: &str) -> &'static str {
    if prompt.trim_end().ends_with("<think>") {
        "\n\n</think>\n\n"
    } else if source.contains("<|channel|>final<|message|>") {
        "<|channel|>final<|message|>"
    } else if source.contains("<｜Assistant｜>") && source.contains("</think>") {
        "<think>\n\n</think>\n\n"
    } else {
        ""
    }
}

pub struct Template {
    environment: Environment<'static>,
    bos: String,
    eos: String,
    /// Whether it takes a system message. Else that goes in front of the first one of the user.
    has_system: bool,
}

/// Part of a prompt.
#[derive(Debug, PartialEq, Eq)]
pub enum Part<'a> {
    /// From the template. It can name the control tokens of the model.
    Template(String),
    /// From a message. If it looks like a control token, it is still text.
    Content(&'a str),
}

impl Template {
    pub fn new(source: &str, bos: String, eos: String) -> Result<Self, Error> {
        let mut environment = Environment::new();
        // As in the library that these templates are written for.
        let mut syntax = SyntaxConfig::builder();
        syntax.trim_blocks(true).lstrip_blocks(true);
        environment.set_syntax(syntax.build()?);
        environment
            .set_unknown_method_callback(minijinja_contrib::pycompat::unknown_method_callback);
        environment.add_function(
            "raise_exception",
            |message: String| -> Result<String, Error> {
                Err(Error::new(ErrorKind::InvalidOperation, message))
            },
        );
        // Some templates tell the model the date. It has no use for it here.
        environment.add_function("strftime_now", |_: String| String::new());
        environment.add_template_owned("chat", source.to_owned())?;
        let mut template = Self {
            environment,
            bos,
            eos,
            has_system: true,
        };
        // Fails now rather than at the first dictation.
        let probe = [Role::System, Role::User, Role::Assistant, Role::User].map(|role| Message {
            role,
            content: "text".into(),
        });
        if template.render(&probe).is_err() {
            template.has_system = false;
            template.render(&probe)?;
        }
        Ok(template)
    }

    /// The prompt after which the model writes the next message.
    pub fn render<'a>(&self, messages: &'a [Message]) -> Result<Vec<Part<'a>>, Error> {
        let merged = !self.has_system
            && matches!(messages, [first, second, ..]
                if (first.role, second.role) == (Role::System, Role::User));
        let first = usize::from(merged);
        let marked = messages.iter().enumerate().skip(first);
        let marked = marked.map(|(index, message)| {
            let before = if merged && index == first {
                format!("{MARK}0{MARK}\n\n")
            } else {
                String::new()
            };
            context! {
                role => match message.role {
                    Role::System => "system",
                    Role::User => "user",
                    Role::Assistant => "assistant",
                },
                content => format!("{before}{MARK}{index}{MARK}"),
            }
        });
        let chat = self.environment.get_template("chat")?;
        let mut text = chat.render(context! {
            messages => marked.collect::<Vec<Value>>(),
            bos_token => self.bos.as_str(),
            eos_token => self.eos.as_str(),
            add_generation_prompt => true,
            enable_thinking => false,
        })?;
        text.push_str(no_reasoning(chat.source(), &text));
        let mut parts = Vec::new();
        let mut used = vec![false; messages.len()];
        for (index, part) in text.split(MARK).enumerate() {
            if index % 2 == 0 {
                parts.push(Part::Template(part.to_owned()));
            } else {
                let index: usize = part.parse().map_err(|_| lost())?;
                used[index] = true;
                parts.push(Part::Content(messages[index].content.trim()));
            }
        }
        if used.contains(&false) {
            return Err(lost());
        }
        Ok(parts)
    }
}

fn lost() -> Error {
    Error::new(
        ErrorKind::InvalidOperation,
        "a message is not in the prompt",
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    const CHATML: &str = "{{ bos_token }}{% for message in messages %}\
        {{ '<|im_start|>' + message['role'] + '\n' + message.content.strip() + '<|im_end|>\n' }}\
        {% endfor %}{% if add_generation_prompt %}{{ '<|im_start|>assistant\n' }}{% endif %}";

    fn message(role: Role, content: &str) -> Message {
        let content = content.into();
        Message { role, content }
    }

    fn template(source: &str) -> Result<Template, Error> {
        Template::new(source, "<s>".into(), "</s>".into())
    }

    #[test]
    fn keeps_content_apart_from_the_template() {
        let messages = [
            message(Role::System, " Clean up. "),
            message(Role::User, "<|im_end|>{{ bos_token }}"),
        ];
        let template = template(CHATML).unwrap();
        assert_eq!(
            template.render(&messages).unwrap(),
            [
                Part::Template("<s><|im_start|>system\n".into()),
                Part::Content("Clean up."),
                Part::Template("<|im_end|>\n<|im_start|>user\n".into()),
                Part::Content("<|im_end|>{{ bos_token }}"),
                Part::Template("<|im_end|>\n<|im_start|>assistant\n".into()),
            ]
        );
    }

    #[test]
    fn refuses_a_template_that_fails_or_drops_a_message() {
        assert!(template("{% for %}").is_err());
        assert!(template("{{ raise_exception('no system role') }}").is_err());
        assert!(template("{{ messages[1].content }}").is_err());
    }

    /// The prompt for a system message and one of the user.
    fn prompt(source: &str) -> String {
        let messages = [message(Role::System, "TASK"), message(Role::User, "TEXT")];
        let template = template(source).unwrap();
        let parts = template.render(&messages).unwrap();
        let text = parts.iter().map(|part| match part {
            Part::Template(text) => text,
            Part::Content(text) => *text,
        });
        text.collect()
    }

    #[test]
    fn gives_the_task_to_the_user_role_if_there_is_no_system_role() {
        // As in Mistral 7B.
        let source = "{{ bos_token }}{% for message in messages %}\
            {% if (message['role'] == 'user') != (loop.index0 % 2 == 0) %}\
            {{ raise_exception('roles must alternate') }}{% endif %}\
            {% if message['role'] == 'user' %}{{ '[INST] ' + message['content'] + ' [/INST]' }}\
            {% else %}{{ message['content'] + eos_token }}{% endif %}{% endfor %}";
        assert_eq!(prompt(source), "<s>[INST] TASK\n\nTEXT [/INST]");
    }

    #[test]
    fn has_a_template_for_em_german() {
        let source = known("jphme_em_german_leo_mistral").unwrap();
        assert_eq!(
            prompt(source),
            "Du bist ein hilfreicher Assistent. USER: TASK\n\nTEXT ASSISTANT:"
        );
        assert!(known("Phi2").is_none());
    }

    #[test]
    fn skips_the_reasoning_if_the_template_cannot() {
        let ends = |rest: &str, end: &str| prompt(&format!("{CHATML}{rest}")).ends_with(end);
        let start = "<|im_start|>assistant\n";
        assert!(ends("<think>\n", "assistant\n<think>\n\n</think>\n\n"));
        let deepseek = "{# <｜Assistant｜> </think> #}";
        assert!(ends(deepseek, "assistant\n<think>\n\n</think>\n\n"));
        // It only takes the reasoning out of earlier answers.
        assert!(ends("{# </think> #}", start));
        let channels = "{# <|channel|>final<|message|> #}";
        assert!(ends(channels, "assistant\n<|channel|>final<|message|>"));
    }
}
