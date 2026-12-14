use std::sync::OnceLock;

use comrak::{
    markdown_to_html_with_plugins,
    options::Plugins,
    plugins::syntect::{SyntectAdapter, SyntectAdapterBuilder},
    Options,
};
use regex::Regex;
use syntect::{
    highlighting::ThemeSet,
    html::{css_for_theme_with_class_style, ClassStyle},
};

pub fn markdown(md: &str) -> String {
    static HIGHLIGHT: OnceLock<SyntectAdapter> = OnceLock::new();
    let highlight = HIGHLIGHT.get_or_init(|| SyntectAdapterBuilder::new().css().build());

    let mut options = Options::default();
    options.extension.strikethrough = true;
    options.extension.table = true;
    options.extension.autolink = true;
    options.extension.tasklist = true;
    options.extension.footnotes = true;
    options.extension.math_dollars = true;
    options.extension.cjk_friendly_emphasis = true;
    options.extension.header_id_prefix = Some(String::new());
    options.render.r#unsafe = true;
    options.render.figure_with_caption = true;

    let mut plugins = Plugins::default();
    plugins.render.codefence_syntax_highlighter = Some(highlight);
    let html = markdown_to_html_with_plugins(md, &options, &plugins);
    static FIGS: OnceLock<Regex> = OnceLock::new();
    FIGS.get_or_init(|| {
        Regex::new(
            r"<p>((?:<figure><img[^>]*>(?:<figcaption>[^<]*</figcaption>)?</figure>\s*)+)</p>",
        )
        .unwrap()
    })
    .replace_all(&html, r#"<div class="figs">$1</div>"#)
    .into_owned()
}

pub fn highlight_css() -> &'static str {
    static CSS: OnceLock<String> = OnceLock::new();
    CSS.get_or_init(|| {
        let themes = ThemeSet::load_defaults();
        let css = |name: &str| {
            css_for_theme_with_class_style(&themes.themes[name], ClassStyle::Spaced)
                .unwrap_or_default()
        };
        format!(
            "{}\n@media (prefers-color-scheme: dark) {{\n{}\n}}\n",
            css("InspiredGitHub"),
            css("base16-ocean.dark")
        )
    })
}

pub fn slugify(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars().flat_map(char::to_lowercase) {
        if c.is_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    out.trim_matches('-').to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_match_jekyll_urls() {
        assert_eq!(slugify("Speculative_Decoding,"), "speculative-decoding");
        assert_eq!(
            slugify("Memory-Efficient_Attention"),
            "memory-efficient-attention"
        );
        assert_eq!(slugify("PS"), "ps");
        assert_eq!(slugify("논문읽기"), "논문읽기");
    }

    #[test]
    fn renders_math_html_and_captions() {
        let html = markdown("$x$ <s>a</s>\n\n![](/a.png \"cap\")\n");
        assert!(html.contains(r#"data-math-style="inline""#));
        assert!(html.contains("<s>a</s>"));
        assert!(html.contains("<div class=\"figs\"><figure><img src=\"/a.png\""));
        assert!(html.contains("<figcaption>cap</figcaption></figure></div>"));
        assert!(!html.contains("<p><figure>"));
    }

    #[test]
    fn groups_only_image_only_paragraphs() {
        let html = markdown("![](/a.png) ![](/b.png)\n\n![](/c.png) after\n\n![](/d.png \"x\")\n");
        assert!(html.contains(
            r#"<div class="figs"><figure><img src="/a.png" alt="" /></figure> <figure><img src="/b.png" alt="" /></figure></div>"#
        ));
        assert!(html.contains(r#"<p><figure><img src="/c.png" alt="" /></figure> after</p>"#));
        assert!(html.contains(r#"<div class="figs"><figure><img src="/d.png" alt="" title="x" /><figcaption>x</figcaption></figure></div>"#));
        assert_eq!(html.matches("<div").count(), html.matches("</div>").count());
    }
}
