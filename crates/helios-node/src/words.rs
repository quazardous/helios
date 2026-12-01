//! The command line's words in the user's language: a
//! [`helios_core::Message`] looked up in the built-in catalogue of the
//! messages the code builds (`i18n/<locale>/messages.ftl`), else its own
//! English. The language is `HELIOS_LANG`, else the first of `LC_ALL`,
//! `LC_MESSAGES` and `LANG` set (`fr_FR.UTF-8` reads `fr`).
//!
//! A small reader over Fluent, without the desktop's translation plugin:
//! the CLI stays free of the GUI's crates.

use fluent_bundle::{FluentArgs, FluentBundle, FluentResource, FluentValue};
use helios_core::{Arg, Message};

/// The translated catalogues built in, by language.
const CATALOGUES: &[(&str, &str)] = &[("fr", include_str!("../../../i18n/fr/messages.ftl"))];

/// The words of one language.
pub struct Words {
    language: String,
    bundle: Option<FluentBundle<FluentResource>>,
}

impl Words {
    /// The language the environment names (`get` reads a variable).
    pub fn from_env(get: impl Fn(&str) -> Option<String>) -> Self {
        let named = ["HELIOS_LANG", "LC_ALL", "LC_MESSAGES", "LANG"]
            .into_iter()
            .find_map(|name| get(name).filter(|v| !v.is_empty()));
        Self::of(named.as_deref().unwrap_or("en"))
    }

    /// The words of `language` (`fr`, `fr-FR`, `fr_FR.UTF-8`); English
    /// when no catalogue has it.
    pub fn of(language: &str) -> Self {
        let short: String = language
            .chars()
            .take_while(char::is_ascii_alphabetic)
            .collect::<String>()
            .to_ascii_lowercase();
        let Some((code, text)) = CATALOGUES.iter().find(|(code, _)| *code == short) else {
            return Self {
                language: "en".into(),
                bundle: None,
            };
        };
        let resource = FluentResource::try_new((*text).to_string()).unwrap_or_else(|(r, _)| r);
        let mut bundle = FluentBundle::new(vec![code.parse().expect("a language code")]);
        // Plain text on a terminal: no bidirectional isolation marks.
        bundle.set_use_isolating(false);
        // A message given twice keeps its first text.
        let _ = bundle.add_resource(resource);
        Self {
            language: (*code).into(),
            bundle: Some(bundle),
        }
    }

    /// The language these words are in (`en`, `fr`).
    pub fn language(&self) -> &str {
        &self.language
    }

    /// `m` in this language, else its English.
    pub fn text(&self, m: &Message) -> String {
        let Some(bundle) = &self.bundle else {
            return m.english.clone();
        };
        if m.key.is_empty() {
            return m.english.clone();
        }
        let Some(pattern) = bundle.get_message(&m.key).and_then(|msg| msg.value()) else {
            return m.english.clone();
        };
        let mut args = FluentArgs::new();
        for (name, arg) in &m.args {
            args.set(name.as_str(), self.value(arg));
        }
        let mut errors = Vec::new();
        let text = bundle.format_pattern(pattern, Some(&args), &mut errors);
        if errors.is_empty() {
            text.into_owned()
        } else {
            m.english.clone()
        }
    }

    fn value(&self, arg: &Arg) -> FluentValue<'static> {
        match arg {
            Arg::Number(n) => FluentValue::from(*n),
            Arg::Text(t) => FluentValue::from(t.clone()),
            Arg::Message(m) => FluentValue::from(self.text(m)),
            Arg::List(l) => FluentValue::from(
                l.items
                    .iter()
                    .map(|a| match a {
                        Arg::Number(n) => n.to_string(),
                        Arg::Text(t) => t.clone(),
                        Arg::Message(m) => self.text(m),
                        Arg::List(_) => String::new(),
                    })
                    .collect::<Vec<_>>()
                    .join(&l.separator),
            ),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_language_comes_from_helios_lang_then_the_locale() {
        let env = |pairs: &'static [(&'static str, &'static str)]| {
            move |name: &str| {
                pairs
                    .iter()
                    .find(|(k, _)| *k == name)
                    .map(|(_, v)| (*v).to_string())
            }
        };
        assert_eq!(Words::from_env(env(&[])).language(), "en");
        assert_eq!(
            Words::from_env(env(&[("LANG", "fr_FR.UTF-8")])).language(),
            "fr"
        );
        assert_eq!(
            Words::from_env(env(&[("HELIOS_LANG", "en"), ("LANG", "fr_FR.UTF-8")])).language(),
            "en"
        );
        assert_eq!(Words::of("de").language(), "en", "no German catalogue");
    }

    #[test]
    fn a_message_is_translated_with_its_arguments_else_its_english_is_kept() {
        let fr = Words::of("fr");
        // Keys through variables: a test's messages stay out of the catalogue.
        let (key, unknown_key) = ("batch-cannot-read", "no-such-key-anywhere");
        let m = Message::new(key, "cannot read { $path }: { $error }")
            .with("path", "/p/a.jpg")
            .with("error", "gone");
        assert_eq!(fr.text(&m), "impossible de lire /p/a.jpg : gone");
        assert_eq!(Words::of("en").text(&m), "cannot read /p/a.jpg: gone");
        let unknown = Message::new(unknown_key, "as it is");
        assert_eq!(fr.text(&unknown), "as it is");
    }
}
