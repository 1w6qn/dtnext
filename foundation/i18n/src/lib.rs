use serde::{Deserialize, Serialize};

pub mod admin;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum Locale {
    #[default]
    #[serde(rename = "zh-CN")]
    ZhCn,
    #[serde(rename = "en-US")]
    EnUs,
}

impl Locale {
    pub fn tag(self) -> &'static str {
        match self {
            Self::ZhCn => "zh-CN",
            Self::EnUs => "en-US",
        }
    }

    pub fn from_cookie(cookie: &str) -> Self {
        match cookie
            .split(';')
            .find_map(|pair| pair.trim().strip_prefix("dtnext-lang="))
        {
            Some("en-US") => Self::EnUs,
            _ => Self::default(),
        }
    }

    // 只渲染内嵌模板与静态译文，不在这里插入用户或内容包数据。
    pub fn render(
        self,
        template: &str,
        translate: impl Fn(&str) -> Option<&'static str>,
    ) -> String {
        let mut html = String::with_capacity(template.len());
        let mut rest = template;
        while let Some((prefix, token)) = rest.split_once("{{") {
            let (key, suffix) = token.split_once("}}").expect("unclosed translation key");
            html.push_str(prefix);
            html.push_str(match key {
                "lang" => self.tag(),
                _ if self == Self::EnUs => translate(key).unwrap_or(key),
                _ => key,
            });
            rest = suffix;
        }
        html.push_str(rest);
        html
    }
}
