//! Substitute config.toml templates. Provider hosts never live in code.

use std::collections::HashMap;

use reqwest::Url;

pub struct TemplateVars<'a> {
    pub base_url: Option<&'a str>,
    pub mal_id: Option<i64>,
    pub anilist_id: i64,
    pub episode: i64,
    pub lang: &'a str,
    pub episode_embed_id: Option<&'a str>,
}

pub fn render(template: &str, vars: &TemplateVars<'_>) -> Option<String> {
    let mut values = HashMap::new();
    values.insert("anilist_id", vars.anilist_id.to_string());
    values.insert("ep", vars.episode.to_string());
    values.insert("lang", vars.lang.to_owned());
    if let Some(base) = vars.base_url {
        values.insert("base_url", base.trim_end_matches('/').to_owned());
    }
    if let Some(mal_id) = vars.mal_id {
        values.insert("mal_id", mal_id.to_string());
    }
    if let Some(id) = vars.episode_embed_id {
        values.insert("episode_embed_id", id.to_owned());
    }

    let mut out = String::with_capacity(template.len() + 16);
    let mut rest = template;
    while let Some(start) = rest.find('{') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        let end = after.find('}')?;
        let name = &after[..end];
        out.push_str(values.get(name)?);
        rest = &after[end + 1..];
    }
    out.push_str(rest);

    let url = Url::parse(&out).ok()?;
    matches!(url.scheme(), "http" | "https").then_some(url.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn renders_only_when_placeholders_are_available() {
        let vars = TemplateVars {
            base_url: Some("https://example.invalid/"),
            mal_id: Some(21),
            anilist_id: 5,
            episode: 3,
            lang: "sub",
            episode_embed_id: None,
        };
        assert_eq!(
            render("{base_url}/mal/{mal_id}/{ep}/{lang}", &vars).as_deref(),
            Some("https://example.invalid/mal/21/3/sub")
        );
        assert!(render("{base_url}/s/{episode_embed_id}/{lang}", &vars).is_none());
        let no_mal = TemplateVars { mal_id: None, ..vars };
        assert!(render("{base_url}/mal/{mal_id}/{ep}/{lang}", &no_mal).is_none());
    }
}
