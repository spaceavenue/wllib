use proc_macro2::{Ident, TokenStream};
use quote::{format_ident, quote};

/// Capitalise the first letter and end with a full stop (`an output` -> `An output.`).
pub fn sentence(s: &str) -> String {
  let mut chars = s.trim().chars();
  let Some(first) = chars.next() else {
    return String::new();
  };
  let mut out: String = first.to_uppercase().collect();
  out.push_str(chars.as_str());
  if !out.ends_with(['.', '!', '?', ':']) {
    out.push('.');
  }
  out
}

/// Doc comment lines with a blank line between paragraphs.
// lines are trimmed to account for XML indents, which Markdown reads as code blocks.
fn doc_lines(paragraphs: &[String]) -> Vec<String> {
  let mut out = Vec::new();
  let paragraphs = paragraphs.iter().map(|p| {
    let lines: Vec<&str> = p.lines().map(str::trim).collect();
    lines.join("\n").trim_matches('\n').to_owned()
  });
  for paragraph in paragraphs.filter(|p| !p.is_empty()) {
    if !out.is_empty() {
      out.push(String::new());
    }
    // square brackets would be read as intra-doc links
    let paragraph = paragraph.replace('[', "\\[").replace(']', "\\]");
    out.extend(paragraph.lines().map(|line| match line {
      "" => String::new(),
      line => format!(" {line}"),
    }));
  }
  out
}

/// `///` comments, one attribute per line.
pub fn doc_attrs(paragraphs: &[String]) -> TokenStream {
  let lines = doc_lines(paragraphs);
  quote!(#(#[doc = #lines])*)
}

/// `//!` comments, one attribute per line.
pub fn inner_doc_attrs(paragraphs: &[String]) -> TokenStream {
  let lines = doc_lines(paragraphs);
  quote!(#(#![doc = #lines])*)
}

pub fn is_keyword(txt: &str) -> bool {
  matches!(
    txt,
    "abstract"
      | "alignof"
      | "as"
      | "async"
      | "await"
      | "become"
      | "box"
      | "break"
      | "const"
      | "continue"
      | "crate"
      | "do"
      | "dyn"
      | "else"
      | "enum"
      | "extern"
      | "false"
      | "final"
      | "fn"
      | "for"
      | "gen"
      | "if"
      | "impl"
      | "in"
      | "let"
      | "loop"
      | "macro"
      | "match"
      | "mod"
      | "move"
      | "mut"
      | "offsetof"
      | "override"
      | "priv"
      | "proc"
      | "pub"
      | "pure"
      | "ref"
      | "return"
      | "Self"
      | "self"
      | "sizeof"
      | "static"
      | "struct"
      | "super"
      | "trait"
      | "true"
      | "try"
      | "type"
      | "typeof"
      | "unsafe"
      | "unsized"
      | "use"
      | "virtual"
      | "where"
      | "while"
      | "yield"
  )
}

pub fn ident(name: &str) -> Ident {
  if name.starts_with(|c: char| c.is_ascii_digit()) {
    return format_ident!("_{name}");
  }
  match name {
    "self" | "Self" | "super" | "crate" => format_ident!("{name}_"),
    keyword if is_keyword(keyword) => format_ident!("r#{keyword}"),
    _ => format_ident!("{name}"),
  }
}

pub fn snake_to_camel(snake: &str) -> String {
  let res = snake
    .split('_')
    .flat_map(|s| {
      let mut first = true;
      s.chars().map(move |c| {
        if first {
          first = false;
          c.to_ascii_uppercase()
        } else {
          c
        }
      })
    })
    .collect::<String>();

  if matches!(res.as_str(), "Self") {
    format!("{res}_")
  } else {
    res
  }
}

#[cfg(test)]
mod tests {
  use super::*;

  #[test]
  fn doc_lines_are_dedented_paragraphs() {
    let paragraphs = [
      "Summary.".to_owned(),
      "\n      First line\n      [x, y]\n\n      Second.\n    ".to_owned(),
      String::new(),
    ];
    assert_eq!(
      doc_lines(&paragraphs),
      [
        " Summary.",
        "",
        " First line",
        " \\[x, y\\]",
        "",
        " Second.",
      ]
    );
  }

  #[test]
  fn ident_escapes_what_rust_rejects() {
    let cases = [
      ("wl_output", "wl_output"),
      ("type", "r#type"),
      ("async", "r#async"),
      ("gen", "r#gen"),
      // these can't be raw identifiers
      ("self", "self_"),
      ("Self", "Self_"),
      ("super", "super_"),
      ("crate", "crate_"),
      // `wl_output.transform` has entries like this
      ("90", "_90"),
    ];
    for (input, expected) in cases {
      assert_eq!(ident(input).to_string(), expected, "ident({input:?})");
    }
  }

  #[test]
  fn snake_to_camel_cases() {
    let cases = [
      ("wl_callback", "WlCallback"),
      ("zwlr_layer_surface_v1", "ZwlrLayerSurfaceV1"),
      ("flipped_90", "Flipped90"),
      ("self", "Self_"),
    ];
    for (input, expected) in cases {
      assert_eq!(snake_to_camel(input), expected, "snake_to_camel({input:?})");
    }
  }
}
