use proc_macro2::{Ident, Literal, TokenStream};
use quote::quote;

use crate::ir::{Arg, Description, Entry, Enum, EnumRef, Interface, Message, Type};
use crate::util::{doc_attrs, ident, inner_doc_attrs, sentence, snake_to_camel};

#[allow(clippy::too_many_lines)]
#[allow(clippy::cast_possible_truncation)]
pub fn interface(iface: &Interface) -> TokenStream {
  let name = &iface.name;
  let ident_name = ident(name);
  let camel_case_name = ident(&snake_to_camel(name));

  let version = Literal::u32_unsuffixed(iface.version);
  let docs = module_docs(iface);
  let marker = snake_to_camel(name);
  let marker_docs = doc_attrs(&[format!(
    "Marker type for `{name}` objects used as `Id<{marker}>`."
  )]);
  let trait_docs = doc_attrs(&[format!(
    "The requests of `{name}` as methods of `Id<{marker}>`."
  )]);
  let event_docs = doc_attrs(&[format!("An event sent by the compositor on `{name}`.")]);
  let parse_fn_docs = doc_attrs(&[
    format!("Decodes a `{name}` event. Returns `Ok(None)` for an unknown opcode."),
    String::new(),
    "# Errors".into(),
    String::new(),
    "Returns an error if reading the event data fails.".into(),
  ]);

  let request_opcodes = opcode_module(name, "request", &iface.requests);
  let event_opcodes = opcode_module(name, "event", &iface.events);

  let (req_declarations, req_definitions): (Vec<_>, Vec<_>) =
    iface.requests.iter().filter_map(request).unzip();

  let requests = if iface.requests.is_empty() {
    quote! {}
  } else {
    quote! {
      #trait_docs
      pub trait Requests {
        #(#req_declarations)*
      }

      impl Requests for Id<#camel_case_name> {
        #(#req_definitions)*
      }
    }
  };

  let (lifetime, fd) = resolve_event_character(&iface.events);

  let (derive, ctx_used) = if fd {
    (quote! { Debug }, quote! { cx })
  } else {
    (quote! { Clone, Copy, Debug, PartialEq, Eq }, quote! { _cx })
  };
  let (event_enum_lifetime, event_msg_lifetime, ret) = if lifetime {
    (quote! { <'a> }, quote! { <'a> }, quote! { Event<'a> })
  } else {
    (quote! {}, quote! { <'_> }, quote! { Self })
  };

  let (event_definition, event_implementation): (Vec<_>, Vec<_>) =
    iface.events.iter().map(event).unzip();

  let events = if iface.events.is_empty() {
    quote! {}
  } else {
    quote! {
      #event_docs
      #[derive(#derive)]
      pub enum Event #event_enum_lifetime {
        #(#event_definition),*
      }

      impl #event_enum_lifetime Event #event_enum_lifetime {
        #parse_fn_docs
        pub fn parse<T: ::wllib::transport::Buffer>(msg: &::wllib::wire::Message #event_msg_lifetime, #ctx_used: &mut Ctx<'_, T>) -> Result<Option<#ret>, WireError> {
          let mut r = msg.args();
          match msg.header.opcode {
            #(#event_implementation),*
            _ => Ok(None),
          }
        }
      }
    }
  };

  let enums = iface.enums.iter().map(enums).collect::<Vec<TokenStream>>();

  let out = quote! {
      pub mod #ident_name {
      #docs
      // #![allow(unused_imports)]
      #![allow(clippy::doc_lazy_continuation, clippy::too_many_arguments, rustdoc::bare_urls)]
      use ::wllib::error::WireError;
      use ::wllib::object::Id;
      use ::wllib::object::Interface;
      use ::wllib::transport::Ctx;
      use ::wllib::wire::Writer;

      #request_opcodes
      #event_opcodes

      #marker_docs
      pub struct #camel_case_name;

      impl Interface for #camel_case_name {
        const NAME: &'static str = #name;
        const VERSION: u32 = #version;
      }

      #requests

      #events

      #(#enums)*
    }
  };
  out
}

fn module_docs(iface: &Interface) -> TokenStream {
  let (summary, text) = iface
    .description
    .as_ref()
    .map_or(("", ""), |d| (d.summary.as_str(), d.text.as_str()));
  let summary = format!("`{}`: {}", iface.name, sentence(summary));
  inner_doc_attrs(&[summary.trim_end().to_owned(), text.to_owned()])
}

fn generic_docs(buf: &mut Vec<String>, desc: Option<&Description>, since: Option<u32>) {
  if let Some(d) = desc {
    buf.push(sentence(&d.summary));
    buf.push(d.text.clone());
  }
  if let Some(v) = since.filter(|v| *v > 1) {
    buf.push(format!("Since version {v}."));
  }
}

fn message_docs(req: &Message) -> TokenStream {
  let mut paragraphs = Vec::new();
  generic_docs(&mut paragraphs, req.description.as_ref(), req.since);

  if let Some(v) = req.deprecated_since {
    paragraphs.push(format!("Deprecated since version {v}."));
  }
  if req.destructor {
    paragraphs.push("This is a destructor. The object is gone once it is sent.".into());
  }
  let args = req
    .args
    .iter()
    .filter(|a| a.ty != Type::NewId)
    .filter_map(|a| {
      a.summary
        .as_ref()
        .map(|s| format!("- `{}`: {}", a.name, sentence(s)))
    })
    .collect::<Vec<String>>();
  paragraphs.push(args.join("\n"));
  doc_attrs(&paragraphs)
}

/// The `request` or `event` module of opcode constants, each documented like the message it
/// numbers. Nothing if there are no messages of that `kind`.
#[allow(clippy::cast_possible_truncation)]
fn opcode_module(iface: &str, kind: &str, messages: &[Message]) -> TokenStream {
  if messages.is_empty() {
    return TokenStream::new();
  }
  let module = ident(kind);
  let module_docs = doc_attrs(&[format!("Opcodes of the {kind}s of `{iface}`.")]);
  let consts = messages.iter().enumerate().map(|(opcode, msg)| {
    let name = ident(&msg.name.to_uppercase());
    let opcode = Literal::u16_unsuffixed(opcode as u16);
    let fallback = msg
      .description
      .is_none()
      .then(|| doc_attrs(&[format!("Opcode of the `{}` {kind}.", msg.name)]));
    let docs = message_docs(msg);
    quote! { #fallback #docs pub const #name: u16 = #opcode; }
  });

  quote! {
    #module_docs
    pub mod #module {
      #(#consts)*
    }
  }
}

fn enum_docs(enum_: &Enum) -> TokenStream {
  let mut paragraphs = Vec::new();
  generic_docs(&mut paragraphs, enum_.description.as_ref(), enum_.since);
  doc_attrs(&paragraphs)
}

fn enum_entry_docs(entry: &Entry) -> TokenStream {
  let mut paragraphs = Vec::new();
  generic_docs(&mut paragraphs, entry.description.as_ref(), entry.since);
  doc_attrs(&paragraphs)
}

fn request(req: &Message) -> Option<(TokenStream, TokenStream)> {
  let name = ident(&req.name);
  let name_uppercase = ident(&req.name.to_uppercase());
  let request_doc = message_docs(req);
  let args = &req.args;
  let mut fds = Vec::new();
  let mut params = Vec::new();
  let mut writes = Vec::new();
  let mut returns = None;
  let mut id_name = None;
  let mut sizes = Vec::new();

  for arg in args {
    let arg_name = ident(&arg.name);
    let ty = resolve_arg_type(arg, false);
    sizes.push(resolve_size(arg));

    match arg.ty {
      Type::Int | Type::Uint | Type::Fixed | Type::Object | Type::String | Type::Array => {
        params.push(quote! { #arg_name: #ty });
        writes.push(resolve_writes(arg));
      }
      Type::NewId => {
        returns = Some(resolve_object_interface(arg.interface.as_ref())?);
        writes.push(quote! { w.u32(#arg_name); });
        id_name = Some(arg_name);
      }
      Type::Fd => {
        params.push(quote! { #arg_name: ::rustix::fd::BorrowedFd<'_> });
        fds.push(quote! { #arg_name });
      }
    }
  }

  let common = quote! {
    cx.send_with(8 #(+ #sizes)*, &[#(#fds),*], |buf| {
      let mut w = Writer::new(buf, self.raw(), request::#name_uppercase);
      #(#writes)*
      w.finish()
    })
  };

  let (ret, body) = match returns {
    Some(path) => (
      quote! { Id<#path> },
      quote! { let #id_name = cx.alloc()?; #common?; Ok(Id::from_raw(#id_name)) },
    ),
    None => (quote! {()}, quote! { #common }),
  };

  let signature = quote! {
    fn #name<T: ::wllib::transport::Buffer>(self, cx: &mut Ctx<'_, T> #(, #params)*) -> Result<#ret, WireError>
  };

  let declaration = quote! { #request_doc #signature; };
  let definition = quote! {
    #signature {
      #body
    }
  };
  Some((declaration, definition))
}

fn event(event: &Message) -> (TokenStream, TokenStream) {
  let mut definition = TokenStream::new();
  let mut implementation = TokenStream::new();

  let name_camel_case = ident(&snake_to_camel(&event.name));
  let name_screaming = ident(&event.name.to_uppercase());
  let event_doc = message_docs(event);
  let args = &event.args;
  let mut fields = Vec::new();
  let mut impl_body = Vec::new();
  let mut reads = Vec::new();

  for arg in args {
    let arg_name = ident(&arg.name);
    let ty = resolve_arg_type(arg, true);
    let arg_doc = if let Some(summary) = arg.summary.as_ref() {
      doc_attrs(&[sentence(summary)])
    } else {
      TokenStream::default()
    };
    fields.push(quote! { #arg_doc #arg_name: #ty });
    reads.push(resolve_reads(arg));
  }

  definition.extend(quote! { #event_doc #name_camel_case });
  if fields.is_empty() {
    impl_body.push(quote! { r.finish()?; Ok(Some(Self::#name_camel_case)) });
  } else {
    definition.extend(quote! { { #(#fields),* } });
    impl_body.push(quote! {
      let event = Self::#name_camel_case { #(#reads)* };
      r.finish()?;
      Ok(Some(event))
    });
  }

  implementation.extend(quote! { event::#name_screaming => { #(#impl_body),* } });
  (definition, implementation)
}

fn enums(enum_: &Enum) -> TokenStream {
  let name = ident(&snake_to_camel(&enum_.name));
  let enum_doc = enum_docs(enum_);
  let from_raw_doc = doc_attrs(&[sentence(
    "Convert a value from the wire. Returns `Unknown` for unrecognized values.",
  )]);
  let raw_doc = doc_attrs(&[sentence("Get the raw value for this variant.")]);
  let entries = &enum_.entries;
  if enum_.bitfield {
    return bitflags(&name, &enum_doc, &from_raw_doc, &raw_doc, entries);
  }
  let mut variants = Vec::new();
  let mut impls = Vec::new();
  let mut first = true;

  for entry in entries {
    let mut current = TokenStream::new();
    let entry_name = ident(&snake_to_camel(&entry.name));
    let entry_val = Literal::u32_unsuffixed(entry.val);
    let entry_doc = enum_entry_docs(entry);
    let entry_summary = if let Some(summary) = entry.summary.as_ref() {
      doc_attrs(&[sentence(summary)])
    } else {
      TokenStream::new()
    };
    current.extend(quote! {#entry_summary #entry_doc});
    if first {
      current.extend(quote! { #[default] });
      first = false;
    }
    current.extend(quote! { #entry_name = #entry_val});
    variants.push(current);
    impls.push(quote! { #entry_val => Self::#entry_name });
  }

  let unknown_doc = doc_attrs(&[sentence("An unknown value. Not part of the protocol.")]);
  if !entries.iter().any(|e| snake_to_camel(&e.name) == "Unknown") {
    variants.push(quote! { #unknown_doc Unknown = 0xffffffff });
  }
  impls.push(quote! { _ => Self::Unknown });

  quote! {
    #enum_doc
    #[repr(u32)]
    #[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
    pub enum #name {
      #(#variants),*
    }

    impl #name {
      #from_raw_doc
      pub const fn from_raw(raw: u32) -> Self {
        match raw {
          #(#impls),*
        }
      }
      #raw_doc
      pub const fn raw(self) -> u32 {
        self as u32
      }
    }
  }
}

fn bitflags(
  name: &Ident,
  enum_doc: &TokenStream,
  from_raw_doc: &TokenStream,
  raw_doc: &TokenStream,
  entries: &[Entry],
) -> TokenStream {
  let mut variants = Vec::new();
  for entry in entries {
    let entry_name = ident(&entry.name.to_uppercase());
    let entry_val = Literal::u32_unsuffixed(entry.val);
    let entry_doc = enum_entry_docs(entry);
    let entry_summary = if let Some(summary) = entry.summary.as_ref() {
      doc_attrs(&[sentence(summary)])
    } else {
      TokenStream::new()
    };
    variants.push(quote! {
      #entry_summary #entry_doc
      const #entry_name = #entry_val;
    });
  }
  quote! {
    ::wllib::bitflags::bitflags! {
      #enum_doc
      #[derive(Clone, Copy, Debug, PartialEq, Eq)]
      pub struct #name: u32 {
        #(#variants)*
      }
    }

    impl #name {
      #from_raw_doc
      pub const fn from_raw(raw: u32) -> Self {
        Self::from_bits_retain(raw)
      }
      #raw_doc
      pub const fn raw(self) -> u32 {
        self.bits()
      }
    }
  }
}

fn resolve_writes(arg: &Arg) -> TokenStream {
  let arg_name = ident(&arg.name);
  let mut res = match arg.ty {
    Type::Int => quote! { w.i32(#arg_name); },
    Type::Uint => quote! { w.u32(#arg_name); },
    Type::Fixed => quote!( w.fixed(#arg_name); ),
    Type::String if arg.allow_null => quote! { w.opt_str(#arg_name); },
    Type::String => quote! { w.str(#arg_name); },
    Type::Array => quote! { w.array(#arg_name); },
    Type::Object if untyped(arg) => quote! { w.u32(#arg_name); },
    Type::Object if arg.allow_null => quote! { w.u32(Id::option_raw(#arg_name)); },
    Type::Object => quote! { w.u32(#arg_name.raw()); },
    Type::NewId | Type::Fd => quote! {},
  };
  if arg.enum_.is_some() {
    res = quote! { w.u32(#arg_name.raw()); }
  }
  quote! { #res }
}

fn resolve_reads(arg: &Arg) -> TokenStream {
  let arg_name = ident(&arg.name);
  let mut res = match arg.ty {
    Type::Int => quote! { r.i32()?, },
    Type::Uint => quote! { r.u32()?, },
    Type::Fixed => quote! { r.fixed()?, },
    Type::String if arg.allow_null => quote! { r.opt_str()?, },
    Type::String => quote! { r.str()?, },
    Type::Array => quote! { r.array()?, },
    Type::Object | Type::NewId if untyped(arg) => quote! { r.u32()?, },
    Type::Object if arg.allow_null => quote! { Id::try_from_raw(r.u32()?), },
    Type::Object | Type::NewId => quote! { Id::from_raw(r.u32()?), },
    Type::Fd => quote! { cx.pop_fd().ok_or(::wllib::wire::MessageError::MissingFd)?, },
  };
  if let Some(enum_) = resolve_enum(arg.enum_.as_ref()) {
    res = quote! { #enum_::from_raw(r.u32()?), }
  }
  quote! { #arg_name: #res }
}

fn resolve_size(arg: &Arg) -> TokenStream {
  let name = ident(&arg.name);
  match arg.ty {
    Type::Int | Type::Uint | Type::Fixed | Type::NewId | Type::Object => quote! { 4 },
    Type::String if arg.allow_null => {
      quote! { 4 + #name.map_or(0, |s| ::wllib::wire::padding(s.len() + 1)) }
    }
    Type::String => quote! { 4 + ::wllib::wire::padding(#name.len() + 1) },
    Type::Array => quote! { 4 + ::wllib::wire::padding(#name.len()) },
    Type::Fd => quote! { 0 },
  }
}

fn resolve_object_interface(iface: Option<&String>) -> Option<TokenStream> {
  let iface_ident = ident(iface?);
  let iface_camel_case = ident(&snake_to_camel(iface?));
  Some(quote! { super::#iface_ident::#iface_camel_case })
}

fn untyped(arg: &Arg) -> bool {
  matches!(arg.ty, Type::Object | Type::NewId) && arg.interface.is_none()
}

fn resolve_arg_type(arg: &Arg, event: bool) -> TokenStream {
  let mut res = match arg.ty {
    Type::Int => quote! { i32 },
    Type::Uint => quote! { u32 },
    Type::Fixed => quote! { ::wllib::wire::Fixed },
    Type::String if event => quote! { &'a str },
    Type::String => quote! { &str },
    Type::Array if event => quote! { &'a [u8] },
    Type::Array => quote! { &[u8] },
    Type::Object | Type::NewId if untyped(arg) => quote! { u32 },
    Type::Object | Type::NewId => {
      let res = resolve_object_interface(arg.interface.as_ref()).unwrap_or_default();
      quote! { Id<#res> }
    }
    Type::Fd if event => quote! { ::rustix::fd::OwnedFd },
    Type::Fd => quote! { ::rustix::fd::BorrowedFd<'_> },
  };
  if let Some(enum_) = resolve_enum(arg.enum_.as_ref()) {
    res = quote! { #enum_ };
  }
  if arg.allow_null && !untyped(arg) && matches!(arg.ty, Type::String | Type::Object) {
    quote! { Option<#res> }
  } else {
    quote! { #res }
  }
}

fn resolve_enum(enum_: Option<&EnumRef>) -> Option<TokenStream> {
  let name = ident(&snake_to_camel(&enum_?.name));
  if let Some(iface) = enum_?.interface.as_ref() {
    let iface = ident(iface);
    return Some(quote! { super::#iface::#name });
  }
  Some(quote! { #name })
}

/// needs a lifetime, has an fd
fn resolve_event_character(msgs: &[Message]) -> (bool, bool) {
  let mut args = msgs.iter().flat_map(|m| &m.args);
  let lifetime = args.any(|a| matches!(a.ty, Type::String | Type::Array));
  let mut args = msgs.iter().flat_map(|m| &m.args);
  let fd = args.any(|a| a.ty == Type::Fd);
  (lifetime, fd)
}

#[cfg(test)]
mod tests {
  use super::*;
  use crate::parse::parse_protocol;

  fn core_interfaces() -> Vec<Interface> {
    let xml = include_str!("../../protocols/wayland.xml");
    parse_protocol(xml, "wayland.xml".into())
      .unwrap()
      .interfaces
  }

  /// Generate `iface`, check that it's valid Rust and format it.
  fn generated(iface: &Interface) -> String {
    let tokens = interface(iface);
    match syn::parse2::<syn::File>(tokens.clone()) {
      Ok(file) => prettyplease::unparse(&file),
      Err(e) => panic!("{}: not valid Rust: {e}\n{tokens}", iface.name),
    }
  }

  /// `code` without whitespace, trailing commas or `::wllib` prefixes so the
  /// assertions don't depend on line wrapping or on how paths are spelled.
  fn flat(code: &str) -> String {
    let mut flat = code.split_whitespace().collect::<String>();
    for module in ["object", "transport", "error", "wire"] {
      flat = flat.replace(&format!("::wllib::{module}::"), "");
    }
    flat.replace("::rustix::fd::", "").replace(",)", ")")
  }

  fn assert_generates(name: &str, needles: &[&str]) {
    let interfaces = core_interfaces();
    let iface = interfaces.iter().find(|i| i.name == name).unwrap();
    let code = generated(iface);
    let flat = flat(&code);
    for needle in needles {
      let needle = needle.split_whitespace().collect::<String>();
      assert!(flat.contains(&needle), "`{needle}` missing from:\n{code}");
    }
  }

  // generated code lives in other crates, which can't `impl Id<_>` directly
  #[test]
  fn requests_are_a_trait_on_the_marker_id() {
    assert_generates(
      "wl_surface",
      &["pub trait Requests {", "impl Requests for Id<WlSurface> {"],
    );
  }

  #[test]
  fn request_arguments_are_parameters() {
    assert_generates(
      "wl_surface",
      &[
        "fn attach(self, cx: &mut Ctx<'_>, buffer: Option<Id<super::wl_buffer::WlBuffer>>, x: i32, y: i32) -> Result<(), WireError>",
        // header, object, int, int
        "Writer::<20>",
      ],
    );
  }

  #[test]
  fn new_id_is_allocated_and_returned() {
    assert_generates(
      "wl_display",
      &[
        "fn sync(self, cx: &mut Ctx<'_>) -> Result<Id<super::wl_callback::WlCallback>, WireError>",
        "cx.alloc()?",
        // header, new_id
        "Writer::<12>",
      ],
    );
  }

  // `create_pool(new_id, fd, size)`: a constructor that also has other arguments
  #[test]
  fn constructor_keeps_its_other_arguments() {
    assert_generates(
      "wl_shm",
      &[
        "fn create_pool(self, cx: &mut Ctx<'_>, fd: BorrowedFd<'_>, size: i32) -> Result<Id<super::wl_shm_pool::WlShmPool>, WireError>",
        // header, new_id, int; the fd travels beside the message
        "Writer::<16>",
        "cx.send(w.finish()?, &[fd])?;",
      ],
    );
  }

  #[test]
  fn untyped_new_id_is_skipped() {
    let interfaces = core_interfaces();
    let registry = interfaces.iter().find(|i| i.name == "wl_registry").unwrap();
    assert!(!flat(&generated(registry)).contains("fnbind("));
  }

  #[test] // checking against existing wl_output
  fn output_bindings() {
    let interfaces = core_interfaces();
    let callback = interfaces
      .iter()
      .find(|i| i.name == "wl_data_device_manager")
      .unwrap();
    let code = generated(callback);
    println!("{code}");
  }

  #[test]
  fn callback_bindings() {
    let interfaces = core_interfaces();
    let callback = interfaces.iter().find(|i| i.name == "wl_callback").unwrap();
    let code = generated(callback);
    // run with `--nocapture` to read it
    println!("{code}");
    for needle in [
      "pub mod wl_callback {",
      "pub mod event {",
      "pub const DONE: u16 = 0;",
      "pub struct WlCallback;",
      "const NAME: &'static str = \"wl_callback\";",
      "const VERSION: u32 = 1;",
    ] {
      assert!(code.contains(needle), "`{needle}` missing from:\n{code}");
    }
  }

  #[test]
  fn opcodes_follow_declaration_order() {
    let interfaces = core_interfaces();
    let display = interfaces.iter().find(|i| i.name == "wl_display").unwrap();
    let code = generated(display);
    for needle in [
      "pub const SYNC: u16 = 0;",
      "pub const GET_REGISTRY: u16 = 1;",
      "pub const ERROR: u16 = 0;",
      "pub const DELETE_ID: u16 = 1;",
    ] {
      assert!(code.contains(needle), "`{needle}` missing from:\n{code}");
    }
  }

  #[test]
  fn every_core_interface_is_valid_rust() {
    for iface in core_interfaces() {
      generated(&iface);
    }
  }

  fn data_control() -> Vec<Interface> {
    let xml = include_str!(
      "../../protocols/wayland-protocols/staging/ext-data-control/ext-data-control-v1.xml"
    );
    parse_protocol(xml, "ext-data-control-v1.xml".into())
      .unwrap()
      .interfaces
  }

  // an enum argument is converted through `raw`/`from_raw`, so the caller doesn't need to know
  // whether it's a plain enum or bitflags (or which interface defines it)
  #[test]
  fn enum_arguments_go_through_raw() {
    assert_generates(
      "wl_data_offer",
      &[
        "dnd_actions: super::wl_data_device_manager::DndAction",
        "w.u32(dnd_actions.raw());",
        "action: super::wl_data_device_manager::DndAction::from_raw(r.u32()?)",
      ],
    );
    assert_generates("wl_output", &["transform: Transform::from_raw(r.u32()?)"]);
  }

  // `Event::parse` of an interface must not leak its `'a` into the requests of the same one
  #[test]
  fn event_lifetimes_stay_out_of_requests() {
    let interfaces = data_control();
    let source = interfaces
      .iter()
      .find(|i| i.name == "ext_data_control_source_v1")
      .unwrap();
    let flat = flat(&generated(source));
    assert!(
      flat.contains("fnoffer(self,cx:&mutCtx<'_>,mime_type:&str)"),
      "{flat}"
    );
    // `send(mime_type, fd)`: the fd comes after a string, and must still be noticed
    assert!(flat.contains("fd:OwnedFd"), "{flat}");
    assert!(
      flat.contains("pubfnparse(msg:&Message<'a>,cx:&mutCtx<'_>)"),
      "{flat}"
    );
  }

  // parallel tests: the answer for one interface must not depend on another one's generation
  #[test]
  fn generation_is_order_independent() {
    let all = data_control();
    let first = generated(&all[0]);
    for iface in &all {
      generated(iface);
    }
    assert_eq!(first, generated(&all[0]));
  }

  #[test]
  fn an_enum_with_its_own_unknown_entry_gets_no_second_one() {
    use crate::ir::{Entry, Enum};
    let entry = |name: &str, val| Entry {
      name: name.into(),
      val,
      since: None,
      summary: None,
      description: None,
    };
    let mut iface = core_interfaces().remove(0);
    iface.enums = vec![Enum {
      name: "kind".into(),
      since: None,
      description: None,
      entries: vec![entry("unknown", 0), entry("known", 1)],
      bitfield: false,
    }];
    let code = generated(&iface);
    assert_eq!(code.matches("Unknown = ").count(), 1, "{code}");
  }

  #[test]
  fn bitflags_are_named_after_their_entries() {
    assert_generates(
      "wl_data_device_manager",
      &[
        "bitflags::bitflags!",
        "pub struct DndAction: u32",
        "const COPY = 1;",
        "pub const fn from_raw(raw: u32) -> Self",
        "pub const fn raw(self) -> u32",
      ],
    );
  }
}
