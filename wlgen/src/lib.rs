//! Compile-time Rust binding generator for Wayland protocols.
//!
//! This library consists of only one core interface: the [`protocol!`] procedural macro. See its
//! documentation for specifics.
//!
//! Wayland protocols, defined as XML files, are parsed into a typed IR. This IR then feeds into the
//! code generation backend. More interfaces may become available in the future, such as the XML
//! parser and the generation backend.

mod generate;
mod ir;
mod parse;
mod util;

use std::path::{Path, PathBuf};

use anyhow::{Context, bail};
use proc_macro2::{TokenStream, TokenTree};
use quote::quote;

use crate::generate::interface;
use crate::parse::parse_protocol;

/// Generate Rust bindings from Wayland protocol XML definitions.
///
/// This macro takes a single argument: a literal string pointing at the relative path of the XML
/// file one wishes to generate bindings for. The path is relative to the `$CARGO_MANIFEST_DIR` of
/// the crate it was called in. A `pub mod <interface>` is generated for all interfaces under a
/// protocol.
///
/// # Examples:
/// ```ignore
/// // An XML file provided by the invoking crate, relative to its Cargo manifest directory:
/// wllib::protocol!("protocols/my-protocol.xml");
/// ```
#[proc_macro]
pub fn protocol(input: proc_macro::TokenStream) -> proc_macro::TokenStream {
  let value = match parse_single_string(input.into()) {
    Ok(s) => s,
    Err(e) => {
      let context = format!("{e:#}");
      return quote! { compile_error!(#context) }.into();
    }
  };
  let path = PathBuf::from(value);
  match protocol_impl(&path) {
    Ok(out) => out.into(),
    Err(e) => {
      let context = format!("{e:#}");
      quote! { compile_error!(#context) }.into()
    }
  }
}

fn protocol_impl(path: &Path) -> anyhow::Result<TokenStream> {
  let proto_file = if let Some(manifest_dir) = std::env::var_os("CARGO_MANIFEST_DIR") {
    let mut dir = PathBuf::from(manifest_dir);
    dir.push(path);
    dir
  } else {
    path.into()
  };
  let text = std::fs::read_to_string(proto_file.clone())?;
  let path_str = proto_file.to_string_lossy();
  let parsed = parse_protocol(&text, path.to_path_buf())?;
  let mut out = TokenStream::new();
  out.extend(quote! { const _: &str = include_str!(#path_str); });
  for iface in parsed.interfaces {
    out.extend(interface(&iface));
  }

  Ok(out)
}
fn parse_single_string(input: TokenStream) -> anyhow::Result<String> {
  let mut iter = input.into_iter();

  let first = iter.next().context("expected a string literal")?;

  if iter.next().is_some() {
    bail!("expected exactly one string literal, found extra tokens");
  }

  let TokenTree::Literal(lit) = first else {
    bail!("expected a string literal");
  };

  let raw = &lit.to_string();
  let inner = raw
    .strip_prefix('"')
    .and_then(|s| s.strip_suffix('"'))
    .context("expected a string literal")?;
  if inner.chars().any(|c| c == '\\') {
    bail!("escape sequences are not supported");
  }
  Ok(inner.to_owned())
}
