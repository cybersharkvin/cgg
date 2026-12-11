//! Receiver-origin narrowing (`--c-profile`): a field written only from an
//! accessor that returns `&object.member` reads only that object's slots.
//! Every unproved step keeps the wider candidate set.

use std::{collections::BTreeSet, fs, path::Path};

use assert_cmd::cargo::cargo_bin_cmd;
use serde_json::Value;
use tempfile::TempDir;

const TYPES_H: &str = r#"
typedef struct encoding ENCODING;
struct encoding { int (*scanners[4])(void); };
struct normal_encoding { ENCODING enc; unsigned char type[2]; };
"#;

const TABLES_C: &str = r#"
static const ENCODING *NS(get_utf8)(void) { return &ns(utf8_encoding).enc; }
static const ENCODING *NS(get_utf16)(void) {
#if BYTEORDER == 1234
  return &ns(little2_encoding).enc;
#elif BYTEORDER == 4321
  return &ns(big2_encoding).enc;
#else
  const short n = 1;
  return (*(const char *)&n ? &ns(little2_encoding).enc
                            : &ns(big2_encoding).enc);
#endif
}
"#;

const IMPL_HEAD: &str = r#"
#include "types.h"
static int normal_prologTok(void) { return 0; }
static int normal_contentTok(void) { return 0; }
static int other_prologTok(void) { return 0; }
static int little2_prologTok(void) { return 0; }
static int big2_prologTok(void) { return 0; }
#define PREFIX(x) normal_##x
#define VTABLE {PREFIX(prologTok), PREFIX(contentTok), 0, 0}, {0, 0}
#define OTHER_VTABLE {other_prologTok, 0, 0, 0}, {0, 0}
#define WIDE_VTABLE {little2_prologTok, 0, 0, 0}, {0, 0}
#define BIG_VTABLE {big2_prologTok, 0, 0, 0}, {0, 0}
static const struct normal_encoding utf8_encoding = {{VTABLE}};
static const struct normal_encoding other_encoding = {{OTHER_VTABLE}};
static const struct normal_encoding little2_encoding = {{WIDE_VTABLE}};
static const struct normal_encoding big2_encoding = {{BIG_VTABLE}};
#ifdef XML_NS
static const struct normal_encoding utf8_encoding_ns = {{VTABLE}};
static const struct normal_encoding little2_encoding_ns = {{WIDE_VTABLE}};
static const struct normal_encoding big2_encoding_ns = {{BIG_VTABLE}};
#endif
#undef PREFIX
#define NS(x) x
#define ns(x) x
#define TPL_C
#include "tables.c"
#undef TPL_C
#undef NS
#undef ns
#ifdef XML_NS
#  define NS(x) x##NS
#  define ns(x) x##_ns
#  define TPL_C
#  include "tables.c"
#  undef TPL_C
#  undef NS
#  undef ns
#endif
#define TOK(enc, state) (((enc)->scanners[state])(enc))
#define PROLOG(enc) TOK(enc, 0)
"#;

fn profile() -> String {
    r#"{"units":{"impl.c":{"XML_NS":1,"BYTEORDER":1234},
                 "tables.c":{"XML_NS":1,"BYTEORDER":1234},
                 "types.h":{}}}"#
        .to_string()
}

/// Write the fixture; `body` is appended to `impl.c`, and `holder_header`
/// moves `struct Parser` into a header the implementation includes.
fn fixture(body: &str, holder_header: bool) -> (TempDir, TempDir) {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    fs::write(src.path().join("types.h"), TYPES_H).unwrap();
    fs::write(src.path().join("tables.c"), TABLES_C).unwrap();
    let (decl, include) = if holder_header {
        fs::write(
            src.path().join("parser.h"),
            "#include \"types.h\"\nstruct Parser { const ENCODING *internal; const ENCODING *wide; };\n",
        )
        .unwrap();
        (String::new(), "#include \"parser.h\"\n".to_string())
    } else {
        (
            "struct Parser { const ENCODING *internal; const ENCODING *wide; };\n"
                .to_string(),
            String::new(),
        )
    };
    let setup = r#"
void setup(struct Parser *p) {
#ifdef XML_NS
  p->internal = get_utf8NS();
  p->wide = get_utf16NS();
#else
  p->internal = get_utf8();
  p->wide = get_utf16();
#endif
}
void run(struct Parser *p) { PROLOG(p->internal); }
void run_wide(struct Parser *p) { PROLOG(p->wide); }
"#;
    fs::write(
        src.path().join("impl.c"),
        format!("{IMPL_HEAD}{include}{decl}{setup}{body}"),
    )
    .unwrap();
    fs::write(src.path().join("profile.json"), profile()).unwrap();
    (src, out)
}

fn graph(src: &Path, out: &Path) -> Value {
    cargo_bin_cmd!("cgg")
        .current_dir(src)
        .args([
            ".",
            "-t",
            "json",
            "--include-external",
            "--include-stdlib",
            "--indirect-calls",
            "--c-profile",
            "profile.json",
            "-o",
        ])
        .arg(out)
        .assert()
        .success();
    serde_json::from_slice(&fs::read(out).unwrap()).unwrap()
}

fn candidates(g: &Value, owner: &str) -> BTreeSet<String> {
    g["edges"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|e| e["resolver"] == "dispatch:field-store")
        .filter(|e| {
            let src = g["callables"][e["src"].as_str().unwrap()]["qualified_name"]
                .as_str()
                .unwrap();
            src.rsplit("::").next() == Some(owner)
        })
        .map(|e| {
            g["callables"][e["dst"].as_str().unwrap()]["qualified_name"]
                .as_str()
                .unwrap()
                .rsplit("::")
                .next()
                .unwrap()
                .to_string()
        })
        .collect()
}

/// The wider join every object of the holder type produces.
const ALL: [&str; 4] = [
    "normal_prologTok",
    "other_prologTok",
    "little2_prologTok",
    "big2_prologTok",
];

fn names(list: &[&str]) -> BTreeSet<String> {
    list.iter().map(|s| (*s).to_string()).collect()
}

#[test]
fn a_field_written_only_from_an_accessor_reads_that_object() {
    let (src, out) = fixture("", false);
    let g = graph(src.path(), &out.path().join("g.json"));
    assert_eq!(candidates(&g, "run"), names(&["normal_prologTok"]));
}

#[test]
fn the_utf16_accessor_follows_the_profile_branch_not_normal() {
    let (src, out) = fixture("", false);
    let g = graph(src.path(), &out.path().join("g.json"));
    assert_eq!(candidates(&g, "run_wide"), names(&["little2_prologTok"]));
}

#[test]
fn another_units_static_getter_is_not_the_external_accessor() {
    let (src, out) = fixture("", false);
    fs::write(
        src.path().join("client.c"),
        r#"
#include "types.h"
struct Client { const ENCODING *enc; };
extern const ENCODING *get_utf8NS(void);
void init_client(struct Client *p) { p->enc = get_utf8NS(); }
#define CLIENT_CALL(x) ((x)->scanners[0]())
void run_client(struct Client *p) { CLIENT_CALL(p->enc); }
"#,
    )
    .unwrap();
    let mut cfg: Value = serde_json::from_str(&profile()).unwrap();
    cfg["units"]["client.c"] = serde_json::json!({});
    fs::write(src.path().join("profile.json"), cfg.to_string()).unwrap();
    let g = graph(src.path(), &out.path().join("g.json"));
    assert_eq!(candidates(&g, "run_client"), names(&ALL));
    assert_eq!(candidates(&g, "run"), names(&["normal_prologTok"]));
}

#[test]
fn an_alias_write_keeps_every_candidate() {
    let (src, out) = fixture(
        "void copy(struct Parser *p, struct Parser *q) { q->internal = p->internal; }\n",
        false,
    );
    let g = graph(src.path(), &out.path().join("g.json"));
    assert_eq!(candidates(&g, "run"), names(&ALL));
}

#[test]
fn an_address_escape_keeps_every_candidate() {
    let (src, out) = fixture(
        "const ENCODING **take(const ENCODING **e) { return e; }\n\
         void leak(struct Parser *p) { take(&p->internal); }\n",
        false,
    );
    let g = graph(src.path(), &out.path().join("g.json"));
    assert_eq!(candidates(&g, "run"), names(&ALL));
}

#[test]
fn a_holder_declared_in_a_header_keeps_every_candidate() {
    let (src, out) = fixture("", true);
    let g = graph(src.path(), &out.path().join("g.json"));
    assert_eq!(candidates(&g, "run"), names(&ALL));
}

#[test]
fn an_initializer_value_keeps_every_candidate() {
    let (src, out) = fixture(
        "static ENCODING other_enc;\n         static struct Parser g = {.internal = &other_enc};\n",
        false,
    );
    let g = graph(src.path(), &out.path().join("g.json"));
    assert_eq!(candidates(&g, "run"), names(&ALL));
}

#[test]
fn an_unknown_accessor_keeps_every_candidate() {
    let (src, out) = fixture(
        "static ENCODING other_enc;\n\
         const ENCODING *get_unknown(void) { return &other_enc; }\n\
         void swap(struct Parser *p) { p->internal = get_unknown(); }\n",
        false,
    );
    let g = graph(src.path(), &out.path().join("g.json"));
    assert_eq!(candidates(&g, "run"), names(&ALL));
}

#[test]
fn an_update_of_the_field_keeps_every_candidate() {
    let (src, out) = fixture("void bump(struct Parser *p) { p->internal++; }\n", false);
    let g = graph(src.path(), &out.path().join("g.json"));
    assert_eq!(candidates(&g, "run"), names(&ALL));
}

#[test]
fn a_parenthesised_receiver_write_keeps_every_candidate() {
    let (src, out) = fixture(
        "void put(struct Parser *p) { (*p).internal = get_utf8NS(); }\n",
        false,
    );
    let g = graph(src.path(), &out.path().join("g.json"));
    assert_eq!(candidates(&g, "run"), names(&ALL));
}

#[test]
fn an_indexed_receiver_write_keeps_every_candidate() {
    let (src, out) = fixture(
        "void put(struct Parser *p) { p[0].internal = get_utf8NS(); }\n",
        false,
    );
    let g = graph(src.path(), &out.path().join("g.json"));
    assert_eq!(candidates(&g, "run"), names(&ALL));
}

#[test]
fn a_write_through_an_unknown_receiver_keeps_every_candidate() {
    let (src, out) = fixture(
        "struct Parser make(void) { struct Parser p; return p; }\n\
         void put(void) { make()->internal = get_utf8NS(); }\n",
        false,
    );
    let g = graph(src.path(), &out.path().join("g.json"));
    assert_eq!(candidates(&g, "run"), names(&ALL));
}

#[test]
fn a_whole_object_copy_keeps_every_candidate() {
    let (src, out) = fixture(
        "void copy(struct Parser *a, struct Parser *b) { *a = *b; }\n",
        false,
    );
    let g = graph(src.path(), &out.path().join("g.json"));
    assert_eq!(candidates(&g, "run"), names(&ALL));
}

#[test]
fn a_local_brace_initializer_keeps_every_candidate() {
    let (src, out) = fixture(
        "static ENCODING other_enc;\n\
         void put(void) { struct Parser q = {.internal = &other_enc}; (void)q; }\n",
        false,
    );
    let g = graph(src.path(), &out.path().join("g.json"));
    assert_eq!(candidates(&g, "run"), names(&ALL));
}

#[test]
fn a_compound_literal_keeps_every_candidate() {
    let (src, out) = fixture(
        "static ENCODING other_enc;\n\
         void put(struct Parser *p) { *p = (struct Parser){.internal = &other_enc}; }\n",
        false,
    );
    let g = graph(src.path(), &out.path().join("g.json"));
    assert_eq!(candidates(&g, "run"), names(&ALL));
}

#[test]
fn without_a_profile_the_graph_is_the_wider_one() {
    let src = TempDir::new().unwrap();
    let out = TempDir::new().unwrap();
    fs::write(src.path().join("types.h"), TYPES_H).unwrap();
    fs::write(src.path().join("tables.c"), TABLES_C).unwrap();
    fs::write(
        src.path().join("impl.c"),
        format!(
            "{IMPL_HEAD}struct Parser {{ const ENCODING *internal; }};\n\
             void setup(struct Parser *p) {{ p->internal = get_utf8NS(); }}\n\
             void run(struct Parser *p) {{ PROLOG(p->internal); }}\n"
        ),
    )
    .unwrap();
    cargo_bin_cmd!("cgg")
        .current_dir(src.path())
        .args([".", "-t", "json", "--indirect-calls", "-o"])
        .arg(out.path().join("g.json"))
        .assert()
        .success();
    let g: Value =
        serde_json::from_slice(&fs::read(out.path().join("g.json")).unwrap()).unwrap();
    assert_eq!(candidates(&g, "run"), names(&ALL));
}
