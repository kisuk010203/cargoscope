//! AST parsing module.
//!
//! Parses a Rust source file with [`syn`] and extracts structural information
//! via four focused visitors: [`UseVisitor`], [`ItemVisitor`], [`ImplVisitor`],
//! and [`CallVisitor`].

use std::path::Path;

use syn::{
    visit::{self, Visit},
    Expr, ExprCall, ExprMethodCall, File, ImplItem, Item, ItemFn, ItemImpl, ItemUse, UseTree,
};

use crate::error::{Error, Result};
use crate::types::{
    CallExpr, ExtractionResult, ImplBlock, ItemInfo, ItemKind, ModDecl, ModulePath, UseImport,
    Visibility,
};

// ---------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------

/// Parse a single Rust source file and extract all structural information.
pub fn parse_file(source: &str, file_path: &Path, module_path: &ModulePath) -> Result<ExtractionResult> {
    let ast: File = syn::parse_str(source).map_err(|e| Error::Parse {
        path: file_path.to_path_buf(),
        message: e.to_string(),
    })?;

    let mut result = ExtractionResult::default();

    // Mod declarations
    ModDeclVisitor::new().collect(&ast, &mut result.mod_decls);

    // Use imports
    UseVisitor::new(module_path.clone()).collect(&ast, &mut result.use_imports);

    // Top-level items
    ItemVisitor::new(module_path.clone()).collect(&ast, &mut result.items);

    // Impl blocks
    ImplVisitor::new().collect(&ast, &mut result.impl_blocks);

    // Call expressions
    CallVisitor::new().collect(&ast, &mut result.call_exprs);

    Ok(result)
}

// ---------------------------------------------------------------------------
// Helpers
// ---------------------------------------------------------------------------

/// Convert a `syn::Path` to a `Vec<String>` of its segments.
fn path_segments(path: &syn::Path) -> Vec<String> {
    path.segments.iter().map(|s| s.ident.to_string()).collect()
}

/// Convert a `syn::Type` to a string representation suitable for display.
fn type_to_string(ty: &syn::Type) -> String {
    match ty {
        syn::Type::Path(tp) => {
            let segs = path_segments(&tp.path);
            segs.join("::")
        }
        syn::Type::Reference(r) => {
            let inner = type_to_string(&r.elem);
            if r.mutability.is_some() {
                format!("&mut {inner}")
            } else {
                format!("&{inner}")
            }
        }
        syn::Type::Tuple(t) => {
            let inner: Vec<_> = t.elems.iter().map(type_to_string).collect();
            format!("({})", inner.join(", "))
        }
        syn::Type::Slice(s) => format!("[{}]", type_to_string(&s.elem)),
        syn::Type::Array(a) => format!("[{}; ...]", type_to_string(&a.elem)),
        syn::Type::Ptr(p) => {
            let inner = type_to_string(&p.elem);
            if p.mutability.is_some() {
                format!("*mut {inner}")
            } else {
                format!("*const {inner}")
            }
        }
        _ => "_".to_owned(),
    }
}

/// Convert a `syn::Visibility` to our `Visibility` enum.
fn convert_visibility(vis: &syn::Visibility) -> Visibility {
    match vis {
        syn::Visibility::Public(_) => Visibility::Public,
        syn::Visibility::Restricted(r) => {
            let path = &r.path;
            let first = path.segments.first().map(|s| s.ident.to_string());
            match first.as_deref() {
                Some("crate") => Visibility::PubCrate,
                Some("super") => Visibility::PubSuper,
                _ => Visibility::Restricted,
            }
        }
        syn::Visibility::Inherited => Visibility::Private,
    }
}

// ---------------------------------------------------------------------------
// ModDeclVisitor
// ---------------------------------------------------------------------------

struct ModDeclVisitor {
    results: Vec<ModDecl>,
}

impl ModDeclVisitor {
    fn new() -> Self {
        Self { results: Vec::new() }
    }

    fn collect(mut self, ast: &File, out: &mut Vec<ModDecl>) {
        self.visit_file(ast);
        out.extend(self.results);
    }
}

impl<'ast> Visit<'ast> for ModDeclVisitor {
    fn visit_item_mod(&mut self, node: &'ast syn::ItemMod) {
        let name = node.ident.to_string();
        let is_inline = node.content.is_some();

        // Look for a `#[path = "..."]` attribute.
        let path_attr = node.attrs.iter().find_map(|attr| {
            if !attr.path().is_ident("path") {
                return None;
            }
            if let syn::Meta::NameValue(nv) = &attr.meta {
                if let syn::Expr::Lit(el) = &nv.value {
                    if let syn::Lit::Str(ls) = &el.lit {
                        return Some(ls.value());
                    }
                }
            }
            None
        });

        self.results.push(ModDecl { name, is_inline, path_attr });

        // Recurse into inline modules.
        visit::visit_item_mod(self, node);
    }
}

// ---------------------------------------------------------------------------
// UseVisitor
// ---------------------------------------------------------------------------

struct UseVisitor {
    source_module: ModulePath,
    results: Vec<UseImport>,
}

impl UseVisitor {
    fn new(source_module: ModulePath) -> Self {
        Self { source_module, results: Vec::new() }
    }

    fn collect(mut self, ast: &File, out: &mut Vec<UseImport>) {
        self.visit_file(ast);
        out.extend(self.results);
    }

    /// Recursively flatten a `UseTree` into individual `UseImport`s.
    fn flatten_use_tree(&mut self, tree: &UseTree, prefix: &[String]) {
        match tree {
            UseTree::Path(p) => {
                let mut next = prefix.to_vec();
                next.push(p.ident.to_string());
                self.flatten_use_tree(&p.tree, &next);
            }
            UseTree::Name(n) => {
                let mut segments = prefix.to_vec();
                segments.push(n.ident.to_string());
                self.results.push(UseImport {
                    segments,
                    alias: None,
                    glob: false,
                    source_module: self.source_module.clone(),
                });
            }
            UseTree::Rename(r) => {
                let mut segments = prefix.to_vec();
                segments.push(r.ident.to_string());
                self.results.push(UseImport {
                    segments,
                    alias: Some(r.rename.to_string()),
                    glob: false,
                    source_module: self.source_module.clone(),
                });
            }
            UseTree::Glob(_) => {
                let mut segments = prefix.to_vec();
                segments.push("*".to_owned());
                self.results.push(UseImport {
                    segments,
                    alias: None,
                    glob: true,
                    source_module: self.source_module.clone(),
                });
            }
            UseTree::Group(g) => {
                for item in &g.items {
                    self.flatten_use_tree(item, prefix);
                }
            }
        }
    }
}

impl<'ast> Visit<'ast> for UseVisitor {
    fn visit_item_use(&mut self, node: &'ast ItemUse) {
        self.flatten_use_tree(&node.tree, &[]);
        visit::visit_item_use(self, node);
    }
}

// ---------------------------------------------------------------------------
// ItemVisitor
// ---------------------------------------------------------------------------

struct ItemVisitor {
    module_path: ModulePath,
    results: Vec<ItemInfo>,
}

impl ItemVisitor {
    fn new(module_path: ModulePath) -> Self {
        Self { module_path, results: Vec::new() }
    }

    fn collect(mut self, ast: &File, out: &mut Vec<ItemInfo>) {
        self.visit_file(ast);
        out.extend(self.results);
    }

    fn push(&mut self, name: String, kind: ItemKind, vis: &syn::Visibility) {
        self.results.push(ItemInfo {
            name,
            kind,
            visibility: convert_visibility(vis),
            defined_in: self.module_path.clone(),
        });
    }
}

impl<'ast> Visit<'ast> for ItemVisitor {
    fn visit_item(&mut self, node: &'ast Item) {
        match node {
            Item::Struct(s) => self.push(s.ident.to_string(), ItemKind::Struct, &s.vis),
            Item::Enum(e) => self.push(e.ident.to_string(), ItemKind::Enum, &e.vis),
            Item::Trait(t) => self.push(t.ident.to_string(), ItemKind::Trait, &t.vis),
            Item::Fn(f) => self.push(f.sig.ident.to_string(), ItemKind::Function, &f.vis),
            Item::Const(c) => self.push(c.ident.to_string(), ItemKind::Const, &c.vis),
            Item::Type(t) => self.push(t.ident.to_string(), ItemKind::TypeAlias, &t.vis),
            Item::Macro(m) => {
                if let Some(ident) = &m.ident {
                    self.push(
                        ident.to_string(),
                        ItemKind::Macro,
                        &syn::Visibility::Inherited,
                    );
                }
            }
            _ => {}
        }
        // Do NOT recurse deeper — we only want top-level items.
    }
}

// ---------------------------------------------------------------------------
// ImplVisitor
// ---------------------------------------------------------------------------

struct ImplVisitor {
    results: Vec<ImplBlock>,
}

impl ImplVisitor {
    fn new() -> Self {
        Self { results: Vec::new() }
    }

    fn collect(mut self, ast: &File, out: &mut Vec<ImplBlock>) {
        self.visit_file(ast);
        out.extend(self.results);
    }
}

impl<'ast> Visit<'ast> for ImplVisitor {
    fn visit_item_impl(&mut self, node: &'ast ItemImpl) {
        let self_type = type_to_string(&node.self_ty);

        let trait_path = node.trait_.as_ref().map(|(_, path, _)| path_segments(path));

        let methods = node
            .items
            .iter()
            .filter_map(|item| {
                if let ImplItem::Fn(f) = item {
                    Some(f.sig.ident.to_string())
                } else {
                    None
                }
            })
            .collect();

        self.results.push(ImplBlock { self_type, trait_path, methods });

        visit::visit_item_impl(self, node);
    }
}

// ---------------------------------------------------------------------------
// CallVisitor
// ---------------------------------------------------------------------------

struct CallVisitor {
    current_fn: Option<String>,
    results: Vec<CallExpr>,
}

impl CallVisitor {
    fn new() -> Self {
        Self { current_fn: None, results: Vec::new() }
    }

    fn collect(mut self, ast: &File, out: &mut Vec<CallExpr>) {
        self.visit_file(ast);
        out.extend(self.results);
    }

    fn record_call(&mut self, callee: Vec<String>) {
        if let Some(fn_name) = &self.current_fn {
            self.results.push(CallExpr {
                callee,
                in_function: fn_name.clone(),
            });
        }
    }
}

impl<'ast> Visit<'ast> for CallVisitor {
    fn visit_item_fn(&mut self, node: &'ast ItemFn) {
        let prev = self.current_fn.replace(node.sig.ident.to_string());
        visit::visit_item_fn(self, node);
        self.current_fn = prev;
    }

    fn visit_expr_call(&mut self, node: &'ast ExprCall) {
        if let Expr::Path(ep) = node.func.as_ref() {
            let callee = path_segments(&ep.path);
            self.record_call(callee);
        }
        visit::visit_expr_call(self, node);
    }

    fn visit_expr_method_call(&mut self, node: &'ast ExprMethodCall) {
        let callee = vec![node.method.to_string()];
        self.record_call(callee);
        visit::visit_expr_method_call(self, node);
    }
}

// ---------------------------------------------------------------------------
// Tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn dummy_path() -> PathBuf {
        PathBuf::from("test.rs")
    }

    fn dummy_module() -> ModulePath {
        ModulePath::root()
    }

    fn extract(source: &str) -> ExtractionResult {
        parse_file(source, &dummy_path(), &dummy_module()).unwrap()
    }

    // --- UseVisitor ---

    #[test]
    fn test_use_simple() {
        let src = "use crate::foo::Bar;";
        let result = extract(src);
        assert_eq!(result.use_imports.len(), 1);
        let imp = &result.use_imports[0];
        assert_eq!(imp.segments, vec!["crate", "foo", "Bar"]);
        assert_eq!(imp.alias, None);
        assert!(!imp.glob);
    }

    #[test]
    fn test_use_glob() {
        let src = "use crate::foo::*;";
        let result = extract(src);
        assert_eq!(result.use_imports.len(), 1);
        let imp = &result.use_imports[0];
        assert_eq!(imp.segments, vec!["crate", "foo", "*"]);
        assert!(imp.glob);
    }

    #[test]
    fn test_use_alias() {
        let src = "use crate::foo::Bar as Baz;";
        let result = extract(src);
        assert_eq!(result.use_imports.len(), 1);
        let imp = &result.use_imports[0];
        assert_eq!(imp.segments, vec!["crate", "foo", "Bar"]);
        assert_eq!(imp.alias, Some("Baz".to_owned()));
    }

    #[test]
    fn test_use_nested_group() {
        let src = "use crate::foo::{Bar, Baz};";
        let result = extract(src);
        assert_eq!(result.use_imports.len(), 2);
        let names: Vec<_> = result.use_imports.iter().map(|i| i.segments.last().unwrap().clone()).collect();
        assert!(names.contains(&"Bar".to_owned()));
        assert!(names.contains(&"Baz".to_owned()));
        // All share the same prefix
        for imp in &result.use_imports {
            assert_eq!(&imp.segments[..2], &["crate", "foo"]);
        }
    }

    #[test]
    fn test_use_source_module() {
        let src = "use crate::bar::X;";
        let module = ModulePath::from(["crate", "utils"]);
        let result = parse_file(src, &dummy_path(), &module).unwrap();
        assert_eq!(result.use_imports[0].source_module, module);
    }

    // --- ItemVisitor ---

    #[test]
    fn test_item_struct() {
        let src = "pub struct Foo {}";
        let result = extract(src);
        assert_eq!(result.items.len(), 1);
        let item = &result.items[0];
        assert_eq!(item.name, "Foo");
        assert_eq!(item.kind, ItemKind::Struct);
        assert_eq!(item.visibility, Visibility::Public);
    }

    #[test]
    fn test_item_enum_private() {
        let src = "enum MyEnum { A, B }";
        let result = extract(src);
        assert_eq!(result.items.len(), 1);
        let item = &result.items[0];
        assert_eq!(item.name, "MyEnum");
        assert_eq!(item.kind, ItemKind::Enum);
        assert_eq!(item.visibility, Visibility::Private);
    }

    #[test]
    fn test_item_trait_pub_crate() {
        let src = "pub(crate) trait MyTrait {}";
        let result = extract(src);
        assert_eq!(result.items.len(), 1);
        let item = &result.items[0];
        assert_eq!(item.kind, ItemKind::Trait);
        assert_eq!(item.visibility, Visibility::PubCrate);
    }

    #[test]
    fn test_item_function() {
        let src = "pub fn do_thing() {}";
        let result = extract(src);
        let fns: Vec<_> = result.items.iter().filter(|i| i.kind == ItemKind::Function).collect();
        assert_eq!(fns.len(), 1);
        assert_eq!(fns[0].name, "do_thing");
    }

    #[test]
    fn test_item_const_and_type_alias() {
        let src = "pub const N: usize = 42; pub type Alias = u32;";
        let result = extract(src);
        assert!(result.items.iter().any(|i| i.kind == ItemKind::Const && i.name == "N"));
        assert!(result.items.iter().any(|i| i.kind == ItemKind::TypeAlias && i.name == "Alias"));
    }

    #[test]
    fn test_item_defined_in() {
        let src = "pub struct S {}";
        let module = ModulePath::from(["crate", "graph"]);
        let result = parse_file(src, &dummy_path(), &module).unwrap();
        assert_eq!(result.items[0].defined_in, module);
    }

    // --- ImplVisitor ---

    #[test]
    fn test_impl_inherent() {
        let src = "struct Foo; impl Foo { fn bar(&self) {} fn baz(&self) {} }";
        let result = extract(src);
        let impls: Vec<_> = result.impl_blocks.iter().filter(|b| b.self_type == "Foo").collect();
        assert_eq!(impls.len(), 1);
        assert_eq!(impls[0].trait_path, None);
        assert!(impls[0].methods.contains(&"bar".to_owned()));
        assert!(impls[0].methods.contains(&"baz".to_owned()));
    }

    #[test]
    fn test_impl_trait() {
        let src = "struct Foo; trait MyTrait { fn hello(&self); } impl MyTrait for Foo { fn hello(&self) {} }";
        let result = extract(src);
        let trait_impls: Vec<_> = result.impl_blocks.iter().filter(|b| b.trait_path.is_some()).collect();
        assert_eq!(trait_impls.len(), 1);
        assert_eq!(trait_impls[0].self_type, "Foo");
        let expected_trait: Vec<String> = vec!["MyTrait".into()];
        assert_eq!(trait_impls[0].trait_path.as_deref(), Some(expected_trait.as_slice()));
        assert!(trait_impls[0].methods.contains(&"hello".to_owned()));
    }

    #[test]
    fn test_impl_self_type_path() {
        let src = "impl std::fmt::Display for MyStruct { fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result { todo!() } }";
        let result = extract(src);
        assert!(!result.impl_blocks.is_empty());
        let block = &result.impl_blocks[0];
        assert_eq!(block.self_type, "MyStruct");
        let expected: Vec<String> = vec!["std".into(), "fmt".into(), "Display".into()];
        assert_eq!(block.trait_path.as_deref(), Some(expected.as_slice()));
    }

    // --- CallVisitor ---

    #[test]
    fn test_call_simple() {
        let src = "fn caller() { helper(); }";
        let result = extract(src);
        let calls: Vec<_> = result.call_exprs.iter().filter(|c| c.in_function == "caller").collect();
        assert!(calls.iter().any(|c| c.callee == vec!["helper"]));
    }

    #[test]
    fn test_call_path() {
        let src = "fn caller() { crate::utils::do_thing(); }";
        let result = extract(src);
        let calls: Vec<_> = result.call_exprs.iter().filter(|c| c.in_function == "caller").collect();
        assert!(calls.iter().any(|c| c.callee == vec!["crate", "utils", "do_thing"]));
    }

    #[test]
    fn test_call_method() {
        let src = "fn caller() { let x = vec![1, 2]; x.len(); }";
        let result = extract(src);
        let calls: Vec<_> = result.call_exprs.iter().filter(|c| c.in_function == "caller").collect();
        assert!(calls.iter().any(|c| c.callee == vec!["len"]));
    }

    #[test]
    fn test_call_tracks_enclosing_fn() {
        let src = "fn a() { foo(); } fn b() { bar(); }";
        let result = extract(src);
        assert!(result.call_exprs.iter().any(|c| c.in_function == "a" && c.callee == vec!["foo"]));
        assert!(result.call_exprs.iter().any(|c| c.in_function == "b" && c.callee == vec!["bar"]));
    }

    #[test]
    fn test_call_outside_fn_not_tracked() {
        // Calls not inside any function should not appear.
        let src = "static X: usize = 0;";
        let result = extract(src);
        assert!(result.call_exprs.is_empty());
    }

    // --- ModDeclVisitor ---

    #[test]
    fn test_mod_decl_external() {
        let src = "mod foo;";
        let result = extract(src);
        assert!(result.mod_decls.iter().any(|m| m.name == "foo" && !m.is_inline));
    }

    #[test]
    fn test_mod_decl_inline() {
        let src = "mod foo { pub struct Bar; }";
        let result = extract(src);
        assert!(result.mod_decls.iter().any(|m| m.name == "foo" && m.is_inline));
    }

    #[test]
    fn test_mod_decl_path_attr() {
        let src = r#"#[path = "other.rs"] mod foo;"#;
        let result = extract(src);
        let decl = result.mod_decls.iter().find(|m| m.name == "foo").unwrap();
        assert_eq!(decl.path_attr, Some("other.rs".to_owned()));
    }

    // --- parse_file error ---

    #[test]
    fn test_parse_error() {
        let src = "this is not valid rust }{";
        let err = parse_file(src, &dummy_path(), &dummy_module());
        assert!(err.is_err());
    }
}
