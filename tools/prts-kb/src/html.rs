use html5ever::tokenizer::{
    states::RawKind, BufferQueue, EndTag, Tag, Token, TokenSink, TokenSinkResult, Tokenizer,
};

pub(super) fn extract_text(html: &str) -> String {
    let mut input = BufferQueue::default();
    input.push_back(html.into());
    let mut tokenizer = Tokenizer::new(TextExtractor::default(), Default::default());
    let _ = tokenizer.feed(&mut input);
    tokenizer.end();
    let mut text = tokenizer.sink;
    text.flush();
    if text.output.is_empty() {
        text.output.push('\n');
    }
    text.output
}

fn hidden(tag: &Tag) -> bool {
    matches!(
        &*tag.name,
        "script" | "style" | "noscript" | "audio" | "video"
    ) || tag.attrs.iter().any(|attr| match &*attr.name.local {
        "class" => attr.value.split_whitespace().any(|class| {
            matches!(
                class,
                "mw-editsection"
                    | "navbox"
                    | "navbox-styles"
                    | "toc"
                    | "printfooter"
                    | "catlinks"
                    | "mw-jump-link"
                    | "reference"
                    | "mw-cite-backlink"
            )
        }),
        "style" => {
            let style = attr.value.replace(' ', "").to_ascii_lowercase();
            style.contains("display:none") || style.contains("visibility:hidden")
        }
        _ => false,
    })
}

#[derive(Default)]
struct TextExtractor {
    output: String,
    buf: String,
    prefix: String,
    skip_depth: usize,
    list_depth: usize,
    cell_depth: usize,
    cell_count: usize,
    in_pre: bool,
}

impl TextExtractor {
    fn flush(&mut self) {
        for line in self.buf.trim().split('\n').map(str::trim_end) {
            if !line.is_empty() {
                let prefix = if self.output.is_empty() {
                    self.prefix.trim_start()
                } else {
                    &self.prefix
                };
                self.output.push_str(prefix);
                self.output.push_str(line);
                self.output.push('\n');
            }
        }
        self.buf.clear();
        self.prefix.clear();
    }

    fn space(&mut self) {
        if !self.buf.is_empty() && !self.buf.ends_with(' ') {
            self.buf.push(' ');
        }
    }

    fn line_break(&mut self) {
        if self.cell_depth == 0 {
            self.flush();
        } else {
            self.space();
        }
    }

    fn tag(&mut self, tag: &Tag, opening: bool) {
        let name = &*tag.name;
        if matches!(
            name,
            "br" | "img"
                | "hr"
                | "meta"
                | "link"
                | "input"
                | "source"
                | "area"
                | "base"
                | "col"
                | "embed"
        ) {
            if opening && name == "br" && self.skip_depth == 0 {
                self.line_break();
            }
            return;
        }
        if opening && (self.skip_depth > 0 || hidden(tag)) {
            self.skip_depth += 1;
            return;
        }
        if self.skip_depth > 0 {
            self.skip_depth -= 1;
            return;
        }
        match name {
            "td" | "th" => {
                if opening {
                    if self.cell_depth == 0 && self.cell_count > 0 {
                        self.space();
                        self.buf.push_str("| ");
                    }
                    self.cell_count += 1;
                    self.cell_depth += 1;
                } else {
                    self.cell_depth = self.cell_depth.saturating_sub(1);
                }
            }
            "p" | "div" | "section" | "article" | "blockquote" | "figure" | "figcaption"
            | "table" => self.line_break(),
            "pre" => {
                self.flush();
                self.in_pre = opening;
            }
            "ul" | "ol" | "dl" => {
                self.flush();
                if opening {
                    self.list_depth += 1;
                } else {
                    self.list_depth = self.list_depth.saturating_sub(1);
                }
            }
            _ => self.prefixed_block(name, opening),
        }
    }

    fn prefixed_block(&mut self, name: &str, opening: bool) {
        let prefix = match name {
            "h1" => "# ",
            "h2" => "## ",
            "h3" => "### ",
            "h4" => "#### ",
            "h5" => "##### ",
            "h6" => "###### ",
            "li" | "dt" => "- ",
            "dd" => "  ",
            "tr" => "| ",
            "caption" => "表：",
            _ => return,
        };
        self.flush();
        if opening {
            if name == "tr" {
                self.cell_count = 0;
            } else if name == "li" {
                for _ in 1..self.list_depth {
                    self.prefix.push_str("  ");
                }
            }
            self.prefix.push_str(prefix);
        }
    }
}

impl TokenSink for TextExtractor {
    type Handle = ();

    fn process_token(&mut self, token: Token, _: u64) -> TokenSinkResult<()> {
        match token {
            Token::TagToken(tag) if tag.kind == EndTag => self.tag(&tag, false),
            Token::TagToken(tag) => {
                self.tag(&tag, true);
                if tag.self_closing {
                    self.tag(&tag, false);
                } else {
                    match &*tag.name {
                        "script" => return TokenSinkResult::RawData(RawKind::ScriptData),
                        "style" => return TokenSinkResult::RawData(RawKind::Rawtext),
                        _ => {}
                    }
                }
            }
            Token::CharacterTokens(data) if self.skip_depth == 0 => {
                for ch in data.chars() {
                    if matches!(ch, ' ' | '\t' | '\r' | '\x0c' | '\x0b')
                        || (!self.in_pre && ch.is_whitespace())
                    {
                        self.space();
                    } else {
                        self.buf.push(ch);
                    }
                }
            }
            Token::NullCharacterToken if self.skip_depth == 0 => self.buf.push('\0'),
            _ => {}
        }
        TokenSinkResult::Continue
    }
}
