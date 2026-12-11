use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::fmt;

#[derive(Clone, Copy, Debug, Default, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "kebab-case")]
pub enum LanguagePreference {
    #[default]
    Auto,
    En,
    #[serde(rename = "zh-CN")]
    ZhCn,
}

impl LanguagePreference {
    pub fn locale(self) -> Locale {
        match self {
            Self::Auto => system_locale(),
            Self::En => Locale::English,
            Self::ZhCn => Locale::SimplifiedChinese,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Locale {
    English,
    SimplifiedChinese,
}

#[cfg(windows)]
fn system_locale() -> Locale {
    use windows_sys::Win32::Globalization::GetUserDefaultUILanguage;

    let primary_language = unsafe { GetUserDefaultUILanguage() } & 0x03ff;
    if primary_language == 0x04 {
        Locale::SimplifiedChinese
    } else {
        Locale::English
    }
}

#[cfg(not(windows))]
fn system_locale() -> Locale {
    ["LC_ALL", "LC_MESSAGES", "LANG"]
        .iter()
        .find_map(|key| std::env::var(key).ok().filter(|value| !value.is_empty()))
        .as_deref()
        .map_or(Locale::English, locale_from_tag)
}

#[cfg(any(not(windows), test))]
fn locale_from_tag(tag: &str) -> Locale {
    match tag.split(['-', '_', '.', '@']).next() {
        Some(primary) if primary.eq_ignore_ascii_case("zh") => Locale::SimplifiedChinese,
        _ => Locale::English,
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
enum Argument {
    Raw(String),
    Localized(Box<Text>),
}

#[derive(Clone, Debug, Default, Eq, PartialEq)]
pub struct Text {
    english: &'static str,
    chinese: &'static str,
    arguments: Vec<Argument>,
}

impl Text {
    fn new(english: &'static str, chinese: &'static str) -> Self {
        Self {
            english,
            chinese,
            arguments: Vec::new(),
        }
    }

    pub fn raw(value: impl fmt::Display) -> Self {
        Self::new("{0}", "{0}").with(value)
    }

    pub fn with(mut self, value: impl fmt::Display) -> Self {
        self.arguments.push(Argument::Raw(value.to_string()));
        self
    }

    pub fn with_text(mut self, text: impl Into<Self>) -> Self {
        self.arguments
            .push(Argument::Localized(Box::new(text.into())));
        self
    }

    pub fn joined(self, other: impl Into<Self>) -> Self {
        Message::StatusJoin.with_text(self).with_text(other)
    }

    pub fn is_empty(&self) -> bool {
        self.english.is_empty()
    }

    pub fn localized(&self, locale: Locale) -> Cow<'static, str> {
        let template = match locale {
            Locale::English => self.english,
            Locale::SimplifiedChinese => self.chinese,
        };
        if self.arguments.is_empty() {
            return Cow::Borrowed(template);
        }

        let mut output = String::with_capacity(template.len());
        let mut remainder = template;
        while let Some((literal, placeholder)) = remainder.split_once('{') {
            output.push_str(literal);
            let (index, tail) = placeholder
                .split_once('}')
                .expect("unclosed translation placeholder");
            let position = index
                .parse::<usize>()
                .expect("invalid translation placeholder");
            match &self.arguments[position] {
                Argument::Raw(value) => output.push_str(value),
                Argument::Localized(text) => output.push_str(&text.localized(locale)),
            }
            remainder = tail;
        }
        output.push_str(remainder);
        Cow::Owned(output)
    }
}

impl From<&Text> for Text {
    fn from(value: &Text) -> Self {
        value.clone()
    }
}

impl fmt::Display for Text {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.localized(Locale::English))
    }
}

macro_rules! catalog {
    ($visibility:vis enum $name:ident {
        $($id:ident => ($english:literal, $chinese:literal)),* $(,)?
    }) => {
        #[allow(dead_code)]
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        $visibility enum $name { $($id),* }

        #[allow(dead_code)]
        impl $name {
            #[cfg(test)]
            pub const ALL: &[Self] = &[$(Self::$id),*];

            pub fn with(self, value: impl std::fmt::Display) -> Text {
                Text::from(self).with(value)
            }

            pub fn with_text(self, value: impl Into<Text>) -> Text {
                Text::from(self).with_text(value)
            }

            pub fn localized(self, locale: $crate::i18n::Locale) -> &'static str {
                match (self, locale) {
                    $((Self::$id, $crate::i18n::Locale::English) => $english,
                    (Self::$id, $crate::i18n::Locale::SimplifiedChinese) => $chinese,)*
                }
            }
        }

        impl From<$name> for Text {
            fn from(message: $name) -> Self {
                Self::new(
                    message.localized($crate::i18n::Locale::English),
                    message.localized($crate::i18n::Locale::SimplifiedChinese),
                )
            }
        }

        impl std::fmt::Display for $name {
            fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                formatter.write_str(self.localized($crate::i18n::Locale::English))
            }
        }
    };
}

include!("../../../i18n/desktop/core.rs");

pub mod devices {
    use super::Text;

    include!("../../../i18n/desktop/devices.rs");
}

pub mod network {
    use super::Text;

    include!("../../../i18n/desktop/network.rs");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn placeholders(template: &str) -> Vec<usize> {
        let mut indices = Vec::new();
        let mut rest = template;
        while let Some((literal, after_open)) = rest.split_once('{') {
            assert!(!literal.contains('}'), "{template}");
            let (index, tail) = after_open.split_once('}').expect(template);
            indices.push(index.parse::<usize>().expect(template));
            rest = tail;
        }
        assert!(!rest.contains('}'), "{template}");
        indices.sort_unstable();
        indices.dedup();
        assert!(indices.iter().copied().eq(0..indices.len()), "{template}");
        indices
    }

    #[test]
    fn both_catalogs_define_the_same_arguments() {
        for text in Message::ALL
            .iter()
            .copied()
            .map(Text::from)
            .chain(devices::DeviceMessage::ALL.iter().copied().map(Text::from))
            .chain(network::NetworkMessage::ALL.iter().copied().map(Text::from))
        {
            assert!(!text.english.is_empty());
            assert!(!text.chinese.is_empty());
            assert_eq!(
                placeholders(text.english),
                placeholders(text.chinese),
                "{text:?}"
            );
        }
    }

    #[test]
    fn nested_statuses_render_in_either_language() {
        let text = Message::StatusRow
            .with_text(Message::Network)
            .with_text(Message::Off);
        assert_eq!(text.localized(Locale::English), "Network: Off");
        assert_eq!(text.localized(Locale::SimplifiedChinese), "网络：关闭");
        let detail = Message::ScanTransport
            .with("ADB {device}")
            .with("USB")
            .with_text(Message::AdbOnline)
            .with(7);
        assert!(
            detail
                .localized(Locale::SimplifiedChinese)
                .contains("ADB {device}")
        );
    }

    #[test]
    fn only_chinese_system_locales_select_chinese() {
        assert_eq!(locale_from_tag("zh_CN.UTF-8"), Locale::SimplifiedChinese);
        assert_eq!(locale_from_tag("ZH-TW"), Locale::SimplifiedChinese);
        assert_eq!(locale_from_tag("en_US"), Locale::English);
        assert_eq!(locale_from_tag("ja_JP"), Locale::English);
        assert_eq!(locale_from_tag("C.UTF-8"), Locale::English);
    }
}
