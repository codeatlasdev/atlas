//! "Format document" for files no language server formats (`lib/viewers/format.ts` asks for it). The page sends the
//! text, never a path, so a remote workspace's file formats like a local one. JSON stays in the page.

use std::borrow::Cow;

use biome_formatter::{IndentStyle, IndentWidth, LineWidth, QuoteStyle};
use biome_js_formatter::context::JsFormatOptions;
use biome_js_parser::JsParserOptions;
use biome_json_formatter::context::{JsonFormatOptions, TrailingCommas};
use biome_json_parser::JsonParserOptions;
use biome_languages::JsFileSource;
use serde::Deserialize;

use atlas_i18n::t;

/// What the page sends: the indent unit (`"\t"` or N spaces), the final newline and `max_line_length`.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct FormatStyle {
    indent: String,
    final_newline: bool,
    width: Option<u32>,
}

#[derive(Clone, Copy)]
struct Style {
    tabs: bool,
    indent: u8,
    width: u16,
    /// Code inside a double-quoted attribute.
    in_attribute: bool,
}

impl Style {
    fn biome(self) -> (IndentStyle, IndentWidth, LineWidth) {
        (
            if self.tabs {
                IndentStyle::Tab
            } else {
                IndentStyle::Space
            },
            IndentWidth::try_from(self.indent).unwrap_or_default(),
            LineWidth::try_from(self.width).unwrap_or_default(),
        )
    }
}

fn first_error<D: biome_diagnostics::Diagnostic>(
    text: &str,
    diagnostics: &[D],
) -> Result<(), String> {
    let Some(d) = diagnostics
        .iter()
        .find(|d| d.severity() >= biome_diagnostics::Severity::Error)
    else {
        return Ok(());
    };
    let at = d.location().span.map(|s| {
        let (line, col) = position(text, s.start().into());
        format!("{line}:{col}: ")
    });
    Err(format!(
        "{}{}",
        at.unwrap_or_default(),
        biome_diagnostics::PrintDescription(d)
    ))
}

/// 1-based line and column of a byte offset.
fn position(text: &str, at: usize) -> (usize, usize) {
    let before = &text[..text.floor_char_boundary(at)];
    let line = before.matches('\n').count() + 1;
    let col = before.rsplit('\n').next().unwrap_or("").chars().count() + 1;
    (line, col)
}

fn js(text: &str, source: JsFileSource, style: Style) -> Result<String, String> {
    let parsed = biome_js_parser::parse(text, source, JsParserOptions::default());
    first_error(text, parsed.diagnostics())?;
    let (s, i, w) = style.biome();
    let options = JsFormatOptions::new(source)
        .with_indent_style(s)
        .with_indent_width(i)
        .with_line_width(w)
        .with_quote_style(if style.in_attribute {
            QuoteStyle::Single
        } else {
            QuoteStyle::Double
        });
    let out = biome_js_formatter::format_node(options, &parsed.syntax(), Vec::new())
        .map_err(|e| e.to_string())?;
    Ok(out.print().map_err(|e| e.to_string())?.into_code())
}

fn json(text: &str, jsonc: bool, style: Style) -> Result<String, String> {
    let parser = if jsonc {
        JsonParserOptions::default()
            .with_allow_comments()
            .with_allow_trailing_commas()
    } else {
        JsonParserOptions::default()
    };
    let parsed = biome_json_parser::parse_json(text, parser);
    first_error(text, parsed.diagnostics())?;
    let (s, i, w) = style.biome();
    let options = JsonFormatOptions::default()
        .with_indent_style(s)
        .with_indent_width(i)
        .with_line_width(w)
        .with_trailing_commas(TrailingCommas::None);
    let out =
        biome_json_formatter::format_node(options, &parsed.syntax()).map_err(|e| e.to_string())?;
    Ok(out.print().map_err(|e| e.to_string())?.into_code())
}

fn css(text: &str, syntax: malva::Syntax, style: Style) -> Result<String, String> {
    let mut options = malva::config::FormatOptions::default();
    options.layout.print_width = style.width.into();
    options.layout.use_tabs = style.tabs;
    options.layout.indent_width = style.indent.into();
    // A `style="a: 1; b: 2"` stays on one line.
    options.language.single_line_top_level_declarations = style.in_attribute;
    malva::format_text(text, syntax, &options).map_err(|e| e.to_string())
}

fn markup(text: &str, language: markup_fmt::Language, style: Style) -> Result<String, String> {
    let mut options = markup_fmt::config::FormatOptions::default();
    options.layout.print_width = style.width.into();
    options.layout.use_tabs = style.tabs;
    options.layout.indent_width = style.indent.into();
    // `<script>`/`<style>` indented in HTML and not in Vue, void elements closed with ` />`.
    options.language.script_indent = true;
    options.language.style_indent = true;
    options.language.vue_script_indent = Some(false);
    options.language.vue_style_indent = Some(false);
    options.language.html_void_self_closing = Some(true);
    options.language.doctype_keyword_case = markup_fmt::config::DoctypeKeywordCase::Lower;
    markup_fmt::format_text(text, language, &options, |code, hints| {
        let style = Style {
            width: hints.print_width.min(320) as u16,
            in_attribute: hints.attr,
            ..style
        };
        // An embedded block that does not parse stays as written, the page around it is still formatted.
        Ok(embedded(code, hints.ext, style).map_or(Cow::Borrowed(code), Cow::Owned))
    })
    .map_err(|e| match e {
        // HTML has no syntax errors: a page this parser cannot read (an omitted end tag, say) is still a valid page.
        markup_fmt::FormatError::Syntax(_) if matches!(language, markup_fmt::Language::Html) => {
            t!("native_format_unreliable")
        }
        markup_fmt::FormatError::Syntax(e) => e.to_string(),
        // The closure above never fails.
        markup_fmt::FormatError::External(_) => String::new(),
    })
}

/// A block of code inside another document: `<script>`, `<style>`, a Markdown fence.
fn embedded(code: &str, ext: &str, style: Style) -> Option<String> {
    match ext {
        "js" | "mjs" | "cjs" | "javascript" => js(code, JsFileSource::js_module(), style),
        "jsx" => js(code, JsFileSource::jsx(), style),
        "ts" | "typescript" | "mts" => js(code, JsFileSource::ts(), style),
        "tsx" => js(code, JsFileSource::tsx(), style),
        "json" => json(code, false, style),
        "jsonc" => json(code, true, style),
        "css" => css(code, malva::Syntax::Css, style),
        "scss" => css(code, malva::Syntax::Scss, style),
        "less" => css(code, malva::Syntax::Less, style),
        "yaml" | "yml" => yaml(code, style),
        "graphql" | "gql" => graphql(code, style),
        _ => return None,
    }
    .ok()
}

fn yaml(text: &str, style: Style) -> Result<String, String> {
    let mut options = pretty_yaml::config::FormatOptions::default();
    options.layout.print_width = style.width.into();
    options.layout.indent_width = style.indent.into();
    pretty_yaml::format_text(text, &options).map_err(|e| e.to_string())
}

fn graphql(text: &str, style: Style) -> Result<String, String> {
    // Checked here: pretty_graphql panics while wording some syntax errors.
    if let Some(e) = apollo_parser::Parser::new(text).parse().errors().next() {
        let (line, col) = position(text, e.index());
        return Err(format!("{line}:{col}: {}", e.message()));
    }
    let mut options = pretty_graphql::config::FormatOptions::default();
    options.layout.print_width = style.width.into();
    options.layout.use_tabs = style.tabs;
    options.layout.indent_width = style.indent.into();
    pretty_graphql::format_text(text, &options).map_err(|e| e.to_string())
}

fn markdown(text: &str, style: Style) -> Result<String, String> {
    let config = dprint_plugin_markdown::configuration::ConfigurationBuilder::new()
        .line_width(style.width.into())
        .build();
    let out = dprint_plugin_markdown::format_text(
        text,
        &config,
        &Default::default(),
        |tag, code, width| {
            let style = Style {
                width: width.min(320) as u16,
                ..style
            };
            Ok(embedded(code, tag, style))
        },
    )
    .map_err(|e| e.to_string())?;
    Ok(out.unwrap_or_else(|| text.to_owned()))
}

fn run(text: &str, lang: &str, style: Style) -> Result<String, String> {
    match lang {
        "jsonc" => json(text, true, style),
        // `.js` files hold JSX often enough.
        "javascript" | "jsx" => js(text, JsFileSource::jsx(), style),
        // A `.d.ts` declares constants without a value, which only a declaration file may.
        "typescript" => js(text, JsFileSource::ts(), style)
            .or_else(|e| js(text, JsFileSource::d_ts(), style).map_err(|_| e)),
        "tsx" => js(text, JsFileSource::tsx(), style),
        "css" => css(text, malva::Syntax::Css, style),
        "scss" => css(text, malva::Syntax::Scss, style),
        "less" => css(text, malva::Syntax::Less, style),
        "html" => markup(text, markup_fmt::Language::Html, style),
        "vue" => markup(text, markup_fmt::Language::Vue, style),
        "yaml" => yaml(text, style),
        "graphql" => graphql(text, style),
        "markdown" => markdown(text, style),
        other => Err(format!("no formatter for {other}")),
    }
}

/// The recursive parsers abort the process when they run out of stack, which no `catch_unwind` stops: the input is
/// bounded and formatted on a thread whose stack fits the worst of it (CSS takes 4.6 KB a level, a chain of `!` 530
/// bytes). Only the pages a run touches are committed.
const MAX_BYTES: usize = 1 << 20;
const MAX_DEPTH: usize = 5000;
const STACK: usize = 512 << 20;

fn too_deep(text: &str) -> bool {
    let mut depth = 0usize;
    text.bytes().any(|b| {
        match b {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth = depth.saturating_sub(1),
            _ => {}
        }
        depth > MAX_DEPTH
    })
}

fn format(text: &str, lang: &str, style: &FormatStyle) -> Result<String, String> {
    if text.len() > MAX_BYTES || too_deep(text) {
        return Err(t!("native_format_too_big"));
    }
    let tabs = style.indent.starts_with('\t');
    let options = Style {
        tabs,
        indent: if tabs {
            2
        } else {
            style.indent.len().clamp(1, 24) as u8
        },
        width: style.width.map_or(80, |w| w.clamp(1, 320) as u16),
        in_attribute: false,
    };
    let once = |text: &str| {
        let mut out = run(text, lang, options)?;
        out.truncate(out.trim_end_matches('\n').len());
        if style.final_newline {
            out.push('\n');
        }
        Ok::<_, String>(out)
    };
    std::thread::scope(|s| {
        std::thread::Builder::new()
            .stack_size(STACK)
            .spawn_scoped(s, || {
                let out = once(text)?;
                // A result the next run would change again is not a formatted file.
                if out != text && once(&out).ok().as_ref() != Some(&out) {
                    return Err(t!("native_format_unreliable"));
                }
                Ok(out)
            })
            .map_err(|e| e.to_string())?
            .join()
            .map_err(|_| t!("native_format_crashed"))?
    })
}

/// The formatted text, or why there is none: the syntax error with its place, as the formatter words it.
#[tauri::command]
pub async fn format_document(
    text: String,
    lang: String,
    style: FormatStyle,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || format(&text, &lang, &style))
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    fn style(indent: &str) -> FormatStyle {
        FormatStyle {
            indent: indent.into(),
            final_newline: true,
            width: None,
        }
    }

    async fn run_command(text: &str, lang: &str) -> Result<String, String> {
        format_document(text.into(), lang.into(), style("  ")).await
    }

    /// (language, unformatted, formatted, broken)
    const CASES: &[(&str, &str, &str, &str)] = &[
        (
            "jsonc",
            "// c\n{\"a\":1}",
            "// c\n{ \"a\": 1 }\n",
            "{\"a\":",
        ),
        ("css", "a{color:red}", "a {\n  color: red;\n}\n", "a{color:"),
        (
            "scss",
            "a{b{c:d}}",
            "a {\n  b {\n    c: d;\n  }\n}\n",
            "a{b{",
        ),
        (
            "less",
            "@x:1px;a{width:@x}",
            "@x: 1px;\na {\n  width: @x;\n}\n",
            "a{",
        ),
        ("html", "<div><p>hi</p></div>", "<div><p>hi</p></div>\n", ""),
        (
            "vue",
            "<template><div :a=\"b === 'c'\"/></template>\n<script setup lang=\"ts\">\nconst a:number=1\n</script>",
            "<template><div :a=\"b === 'c'\" /></template>\n<script setup lang=\"ts\">\nconst a: number = 1;\n</script>\n",
            "<template><div></template>",
        ),
        ("yaml", "a:   1\n", "a: 1\n", "a: [1"),
        (
            "markdown",
            "#  T\n*  a\n\n```ts\nconst a=1\n```",
            "# T\n\n- a\n\n```ts\nconst a = 1;\n```\n",
            "",
        ),
        (
            "javascript",
            "const a=<b c='d'/>",
            "const a = <b c=\"d\" />;\n",
            "const =",
        ),
        ("jsx", "const a=<b/>", "const a = <b />;\n", "const a=<b>"),
        (
            "typescript",
            "let a:string='x'",
            "let a: string = \"x\";\n",
            "let a:=",
        ),
        (
            "tsx",
            "const a=(x:number)=><b>{x}</b>",
            "const a = (x: number) => <b>{x}</b>;\n",
            "const a=<",
        ),
        (
            "graphql",
            "query{a{b}}",
            "query {\n  a {\n    b\n  }\n}\n",
            "query {",
        ),
    ];

    #[tokio::test]
    async fn every_language_formats_and_leaves_formatted_text_alone() {
        let mut wrong = Vec::new();
        for (lang, input, want, _) in CASES {
            for text in [input, want] {
                let out = run_command(text, lang).await;
                if out.as_deref() != Ok(*want) {
                    wrong.push((*lang, *text, out));
                }
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    #[tokio::test]
    async fn a_syntax_error_is_an_error_not_a_rewrite() {
        let mut wrong = Vec::new();
        for (lang, _, _, broken) in CASES.iter().filter(|c| !c.3.is_empty()) {
            let out = run_command(broken, lang).await;
            if !matches!(&out, Err(why) if !why.is_empty() && *why != t!("native_format_crashed")) {
                wrong.push((*lang, *broken, out));
            }
        }
        assert!(wrong.is_empty(), "{wrong:#?}");
    }

    /// A page Atlas's own docs hold: one line, inline `style` attributes. A second run used to change it again.
    const ONE_LINE_PAGE: &str = r#"<!doctype html><html><body style="margin:0;background:#fff;font:16px sans-serif"><h1>one infinite CSS animation</h1><div style="width:12px;height:12px;border-radius:6px;background:#2a6;animation:p 1.4s ease-in-out infinite"></div><style>@keyframes p{0%,100%{opacity:1}50%{opacity:.35}}</style></body></html>"#;

    #[tokio::test]
    async fn formatting_twice_gives_the_same_text_or_a_refusal() {
        match run_command(ONE_LINE_PAGE, "html").await {
            Ok(out) => assert_eq!(run_command(&out, "html").await, Ok(out)),
            Err(why) => assert_eq!(why, t!("native_format_unreliable")),
        }
    }

    #[tokio::test]
    async fn a_result_the_next_run_would_change_is_refused() {
        let page = format!(
            "<template>\n  <div :class=\"[{}]\">x</div>\n</template>\n",
            ["someCondition && 'class-name'"; 4].join(", ")
        );
        let out = run_command(&page, "vue").await;
        assert_eq!(out, Err(t!("native_format_unreliable")));
    }

    #[tokio::test]
    async fn a_style_attribute_stays_on_one_line() {
        let out = run_command(r#"<div style="width:1px;height:2px"></div>"#, "html").await;
        assert_eq!(
            out.as_deref(),
            Ok("<div style=\"width: 1px; height: 2px\"></div>\n")
        );
    }

    #[tokio::test]
    async fn valid_html_the_formatter_cannot_read_is_not_called_a_syntax_error() {
        for page in ["<ul><li><p>a</ul>", "<div><p></div>"] {
            let out = run_command(page, "html").await;
            assert_eq!(out, Err(t!("native_format_unreliable")), "{page}");
        }
    }

    #[tokio::test]
    async fn the_style_of_the_editorconfig_is_used() {
        let style = FormatStyle {
            indent: "\t".into(),
            final_newline: false,
            width: Some(20),
        };
        let out = format_document(
            "const a=[11111,22222,33333]".into(),
            "typescript".into(),
            style,
        );
        assert_eq!(
            out.await.as_deref(),
            Ok("const a = [\n\t11111, 22222,\n\t33333,\n];")
        );
    }

    #[tokio::test]
    async fn a_declaration_file_formats() {
        let out = run_command("export const a:string", "typescript").await;
        assert_eq!(out.as_deref(), Ok("export const a: string;\n"));
    }

    #[tokio::test]
    async fn input_that_would_overflow_the_stack_is_refused_or_survived() {
        let deep = "a{".repeat(20_000);
        assert_eq!(
            run_command(&deep, "css").await,
            Err(t!("native_format_too_big"))
        );
        let chain = format!("{}x", "!".repeat(50_000));
        let out = run_command(&chain, "javascript").await;
        assert_ne!(out, Err(t!("native_format_crashed")));
    }
}
