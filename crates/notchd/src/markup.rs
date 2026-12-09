//! Markdown to Pango markup, for text the extension shows with `set_markup()`.

use pulldown_cmark::{Event, Options, Parser, Tag, TagEnd};

/// Pango needs these five escaped in text.
pub fn escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&#39;")
}

/// Converts the Markdown agents write (headings, emphasis, code, lists, quotes, links,
/// tables) to Pango markup. Anything else is kept as escaped text.
pub fn markdown(text: &str) -> String {
    let options =
        Options::ENABLE_STRIKETHROUGH | Options::ENABLE_TABLES | Options::ENABLE_TASKLISTS;
    let mut out = String::new();
    // One entry per open list: the next number for ordered lists, `None` for bullets.
    let mut lists: Vec<Option<u64>> = Vec::new();

    for event in Parser::new_ext(text, options) {
        match event {
            Event::Start(tag) => match tag {
                Tag::Heading { .. } => out.push_str("<span weight=\"bold\" size=\"large\">"),
                Tag::Strong => out.push_str("<b>"),
                Tag::Emphasis | Tag::BlockQuote(_) => out.push_str("<i>"),
                Tag::Strikethrough => out.push_str("<s>"),
                Tag::Link { .. } => out.push_str("<u>"),
                Tag::CodeBlock(_) => out.push_str("<tt>"),
                Tag::List(start) => {
                    // A nested list starts on its own line, after its parent item's text.
                    if !lists.is_empty() && !out.ends_with('\n') {
                        out.push('\n');
                    }
                    lists.push(start);
                }
                Tag::Item => {
                    out.push_str(&"  ".repeat(lists.len().saturating_sub(1)));
                    match lists.last_mut() {
                        Some(Some(number)) => {
                            out.push_str(&format!("{number}. "));
                            *number += 1;
                        }
                        _ => out.push_str("• "),
                    }
                }
                _ => {}
            },
            Event::End(tag) => match tag {
                TagEnd::Heading(_) => out.push_str("</span>\n\n"),
                TagEnd::Paragraph => out.push_str(if lists.is_empty() { "\n\n" } else { "\n" }),
                TagEnd::Strong => out.push_str("</b>"),
                TagEnd::Emphasis => out.push_str("</i>"),
                TagEnd::BlockQuote(_) => out.push_str("</i>\n"),
                TagEnd::Strikethrough => out.push_str("</s>"),
                TagEnd::Link => out.push_str("</u>"),
                TagEnd::CodeBlock => out.push_str("</tt>\n"),
                TagEnd::List(_) => {
                    lists.pop();
                    if lists.is_empty() {
                        out.push('\n');
                    }
                }
                TagEnd::Item | TagEnd::TableHead | TagEnd::TableRow => {
                    if !out.ends_with('\n') {
                        out.push('\n');
                    }
                }
                TagEnd::TableCell => out.push_str("  "),
                TagEnd::Table => out.push('\n'),
                _ => {}
            },
            Event::Text(text) | Event::Html(text) | Event::InlineHtml(text) => {
                out.push_str(&escape(&text));
            }
            Event::Code(code) => out.push_str(&format!("<tt>{}</tt>", escape(&code))),
            Event::SoftBreak => out.push(' '),
            Event::HardBreak => out.push('\n'),
            Event::Rule => out.push_str("―――――\n\n"),
            Event::TaskListMarker(done) => out.push_str(if done { "☑ " } else { "☐ " }),
            _ => {}
        }
    }
    out.trim_end().to_owned()
}

/// A block of code (for example a shell command) shown as it is.
pub fn code_block(code: &str) -> String {
    format!("<tt>{}</tt>", escape(code.trim_end()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn inline_styles() {
        assert_eq!(
            markdown("Run **cargo** with `--release` and *care*, not ~~haste~~."),
            "Run <b>cargo</b> with <tt>--release</tt> and <i>care</i>, not <s>haste</s>."
        );
    }

    #[test]
    fn headings_paragraphs_and_lists() {
        let md = "# Plan\n\nTwo steps:\n\n1. Build\n2. Test\n   - unit\n   - live\n\nDone.";
        assert_eq!(
            markdown(md),
            "<span weight=\"bold\" size=\"large\">Plan</span>\n\nTwo steps:\n\n\
             1. Build\n2. Test\n  • unit\n  • live\n\nDone."
        );
    }

    #[test]
    fn code_blocks_keep_their_lines() {
        assert_eq!(
            markdown("```sh\nls -l\necho \"a < b\"\n```"),
            "<tt>ls -l\necho &quot;a &lt; b&quot;\n</tt>"
        );
    }

    #[test]
    fn everything_is_escaped() {
        assert_eq!(markdown("a & b <script>"), "a &amp; b &lt;script&gt;");
        assert_eq!(
            code_block("rm -rf './x' && echo <done>\n"),
            "<tt>rm -rf &#39;./x&#39; &amp;&amp; echo &lt;done&gt;</tt>"
        );
    }

    #[test]
    fn links_quotes_tasks_and_tables() {
        assert_eq!(markdown("[docs](https://example.com)"), "<u>docs</u>");
        assert_eq!(markdown("> careful"), "<i>careful\n\n</i>");
        assert_eq!(markdown("- [x] done\n- [ ] todo"), "• ☑ done\n• ☐ todo");
        assert_eq!(markdown("| a | b |\n|---|---|\n| 1 | 2 |"), "a  b  \n1  2");
    }
}
