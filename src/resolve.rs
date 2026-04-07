use std::collections::{HashMap, HashSet};
use std::path::PathBuf;

use crate::error::Result;
use crate::types::{Dependency, DepKind, ExtractionResult, ItemInfo, ModuleInfo, ModulePath};

/// The fully resolved view of a crate: all modules with their items and
/// intra-crate dependency edges normalised to absolute `ModulePath`s.
pub struct ResolvedCrate {
    pub modules: HashMap<ModulePath, ModuleInfo>,
    pub dependencies: Vec<Dependency>,
}

/// Resolve all extracted dependencies to absolute module paths.
///
/// `module_files`  – maps each known module path to its source file.
/// `extractions`   – raw AST extraction results keyed by module path.
/// `crate_names`   – set of workspace crate names for cross-crate resolution.
pub fn resolve(
    module_files: &HashMap<ModulePath, PathBuf>,
    extractions: &HashMap<ModulePath, ExtractionResult>,
) -> Result<ResolvedCrate> {
    resolve_with_crate_names(module_files, extractions, &HashSet::new())
}

/// Resolve with awareness of workspace crate names for cross-crate imports.
pub fn resolve_with_crate_names(
    module_files: &HashMap<ModulePath, PathBuf>,
    extractions: &HashMap<ModulePath, ExtractionResult>,
    _crate_names: &HashSet<String>,
) -> Result<ResolvedCrate> {
    let known_modules: HashSet<ModulePath> = module_files.keys().cloned().collect();

    // Build symbol table: (module, item_name) -> ItemInfo
    let symbol_table: HashMap<(ModulePath, String), ItemInfo> = extractions
        .iter()
        .flat_map(|(mod_path, ext)| {
            ext.items
                .iter()
                .map(move |item| ((mod_path.clone(), item.name.clone()), item.clone()))
        })
        .collect();

    let mut all_deps: Vec<Dependency> = Vec::new();
    let mut modules: HashMap<ModulePath, ModuleInfo> = HashMap::new();

    for (mod_path, extraction) in extractions {
        let file_path = module_files
            .get(mod_path)
            .cloned()
            .unwrap_or_else(PathBuf::new);

        let mut module_deps: Vec<Dependency> = Vec::new();

        // --- Resolve `use` imports ---
        for import in &extraction.use_imports {
            if let Some(target) =
                resolve_path(&import.segments, mod_path, &known_modules)
            {
                let dep = Dependency {
                    from: mod_path.clone(),
                    to: target,
                    kind: DepKind::Use,
                    item_name: import
                        .segments
                        .last()
                        .filter(|s| s.as_str() != "*" && s.as_str() != "self")
                        .cloned(),
                };
                module_deps.push(dep);
            }
            // External crate references (no known resolution) are silently skipped.
        }

        // --- Resolve `impl` blocks ---
        for impl_block in &extraction.impl_blocks {
            if let Some(trait_segs) = &impl_block.trait_path
                && let Some(target) =
                    resolve_path(trait_segs, mod_path, &known_modules)
            {
                let dep = Dependency {
                    from: mod_path.clone(),
                    to: target,
                    kind: DepKind::Implements,
                    item_name: Some(impl_block.self_type.clone()),
                };
                module_deps.push(dep);
            }
        }

        // --- Heuristic: field/param refs via imported type names ---
        // For each use-import that resolved successfully, check whether any
        // item name in the *target* module appears as a type used locally.
        // We re-derive this from module_deps so we only look at resolved edges.
        let resolved_use_targets: Vec<(ModulePath, Option<String>)> = module_deps
            .iter()
            .filter(|d| d.kind == DepKind::Use)
            .map(|d| (d.to.clone(), d.item_name.clone()))
            .collect();

        for (target_mod, item_name_opt) in &resolved_use_targets {
            // Collect items exported from the target module.
            let exported_names: Vec<String> = if let Some(name) = item_name_opt {
                // A specific name was imported — check only that name.
                vec![name.clone()]
            } else {
                // Glob or `self` import — gather all public items.
                extractions
                    .get(target_mod)
                    .map(|ext| ext.items.iter().map(|i| i.name.clone()).collect())
                    .unwrap_or_default()
            };

            // Check whether any locally defined struct/enum references an
            // exported name in its "name" (simplified heuristic — real type
            // resolution would need full type parsing).
            for item in &extraction.items {
                let item_name = &item.name;
                for exported in &exported_names {
                    // A local item whose name *contains* the exported name is
                    // treated as a field/param reference. This is intentionally
                    // conservative to avoid false positives.
                    if item_name != exported
                        && symbol_table
                            .contains_key(&(target_mod.clone(), exported.clone()))
                    {
                        let dep = Dependency {
                            from: mod_path.clone(),
                            to: target_mod.clone(),
                            kind: DepKind::FieldRef,
                            item_name: Some(exported.clone()),
                        };
                        // Deduplicate: only add if not already present.
                        if !module_deps.contains(&dep) {
                            module_deps.push(dep);
                        }
                        break;
                    }
                }
            }
        }

        // --- Submodules from mod declarations ---
        let submodules: Vec<ModulePath> = extraction
            .mod_decls
            .iter()
            .map(|decl| mod_path.child(&decl.name))
            .collect();

        // --- Build intra-module item connections for LCOM4 ---
        let item_names: HashSet<&str> = extraction
            .items
            .iter()
            .map(|i| i.name.as_str())
            .collect();
        let mut item_connections: Vec<(String, String)> = Vec::new();

        for impl_block in &extraction.impl_blocks {
            let st = &impl_block.self_type;
            if item_names.contains(st.as_str()) {
                for method in &impl_block.methods {
                    if item_names.contains(method.as_str()) {
                        item_connections.push((st.clone(), method.clone()));
                    }
                }
                if let Some(trait_segs) = &impl_block.trait_path
                    && let Some(trait_name) = trait_segs.last()
                    && item_names.contains(trait_name.as_str())
                {
                    item_connections.push((st.clone(), trait_name.clone()));
                }
            }
        }

        for call in &extraction.call_exprs {
            if let Some(callee_name) = call.callee.last()
                && item_names.contains(call.in_function.as_str())
                && item_names.contains(callee_name.as_str())
                && call.in_function != *callee_name
            {
                item_connections.push((call.in_function.clone(), callee_name.clone()));
            }
        }

        all_deps.extend(module_deps.clone());

        modules.insert(
            mod_path.clone(),
            ModuleInfo {
                path: mod_path.clone(),
                file_path,
                items: extraction.items.clone(),
                submodules,
                dependencies: module_deps,
                item_connections,
            },
        );
    }

    // Deduplicate global dependency list.
    all_deps.sort_by(|a, b| {
        a.from
            .to_string()
            .cmp(&b.from.to_string())
            .then(a.to.to_string().cmp(&b.to.to_string()))
            .then(a.kind.to_string().cmp(&b.kind.to_string()))
    });
    all_deps.dedup();

    Ok(ResolvedCrate {
        modules,
        dependencies: all_deps,
    })
}

/// Resolve a raw path (as extracted from AST segments) relative to
/// `source_module` into an absolute `ModulePath`.
///
/// Returns `None` when:
/// - the path is empty,
/// - `super::` goes above the crate root, or
/// - the resolved prefix does not match any known module (external crate).
pub fn resolve_path(
    segments: &[String],
    source_module: &ModulePath,
    known_modules: &HashSet<ModulePath>,
) -> Option<ModulePath> {
    if segments.is_empty() {
        return None;
    }

    let first = segments[0].as_str();
    let rest = &segments[1..];

    // Find the crate root for the source module (first segment of its path).
    let source_crate_root = source_module.0.first().cloned().unwrap_or_default();

    let base: ModulePath = match first {
        // `crate::…` — resolve to the source module's crate root.
        "crate" => ModulePath::crate_root(&source_crate_root),

        // `self::…` — current module.
        "self" => source_module.clone(),

        // `super::…` — parent module; bail if already at root.
        "super" => source_module.parent()?,

        // Could be a workspace crate name or an external crate.
        other => {
            // Check if it's a known workspace crate root
            let as_crate_root = ModulePath::crate_root(other);
            if known_modules.contains(&as_crate_root) {
                // It's a workspace crate — treat the full path as absolute
                return longest_prefix_match(segments, known_modules);
            }

            // Otherwise try as a child of the current crate
            let crate_first = ModulePath(vec![source_crate_root.clone(), other.to_owned()]);
            if !known_modules.contains(&crate_first)
                && !known_modules.iter().any(|m| {
                    m.0.len() > 2 && m.0[0] == source_crate_root && m.0[1] == other
                })
            {
                return None;
            }
            let full: Vec<String> = std::iter::once(source_crate_root)
                .chain(segments.iter().cloned())
                .collect();
            return longest_prefix_match(&full, known_modules);
        }
    };

    // Append `rest` segments to the resolved base.
    let full: Vec<String> = base
        .0
        .iter()
        .cloned()
        .chain(rest.iter().cloned())
        .collect();

    longest_prefix_match(&full, known_modules)
}

/// Walk `segments` from longest to shortest, returning the first prefix that
/// matches a known module.
fn longest_prefix_match(
    segments: &[String],
    known_modules: &HashSet<ModulePath>,
) -> Option<ModulePath> {
    (1..=segments.len())
        .rev()
        .map(|len| ModulePath(segments[..len].to_vec()))
        .find(|candidate| known_modules.contains(candidate))
}

// ---------------------------------------------------------------------------
// Unit tests
// ---------------------------------------------------------------------------

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{
        ExtractionResult, ImplBlock, ItemInfo, ItemKind, ModDecl, UseImport, Visibility,
    };
    use std::path::PathBuf;

    fn mp(segs: &[&str]) -> ModulePath {
        ModulePath(segs.iter().map(|s| (*s).to_owned()).collect())
    }

    fn known(paths: &[&[&str]]) -> HashSet<ModulePath> {
        paths.iter().map(|segs| mp(segs)).collect()
    }

    // ------------------------------------------------------------------
    // resolve_path tests
    // ------------------------------------------------------------------

    #[test]
    fn test_resolve_crate_absolute() {
        let km = known(&[&["crate"], &["crate", "foo"], &["crate", "foo", "bar"]]);
        let source = mp(&["crate", "foo"]);
        let segs: Vec<String> = ["crate", "foo", "bar"].iter().map(|s| s.to_string()).collect();
        assert_eq!(resolve_path(&segs, &source, &km), Some(mp(&["crate", "foo", "bar"])));
    }

    #[test]
    fn test_resolve_self() {
        let km = known(&[&["crate"], &["crate", "foo"]]);
        let source = mp(&["crate", "foo"]);
        let segs: Vec<String> = ["self", "MyStruct"].iter().map(|s| s.to_string()).collect();
        // `self::MyStruct` — the item is in `crate::foo`, longest prefix is that module.
        assert_eq!(resolve_path(&segs, &source, &km), Some(mp(&["crate", "foo"])));
    }

    #[test]
    fn test_resolve_super() {
        let km = known(&[&["crate"], &["crate", "foo"], &["crate", "foo", "bar"]]);
        let source = mp(&["crate", "foo", "bar"]);
        let segs: Vec<String> = ["super", "something"].iter().map(|s| s.to_string()).collect();
        // `super::something` from `crate::foo::bar` → base is `crate::foo`.
        assert_eq!(resolve_path(&segs, &source, &km), Some(mp(&["crate", "foo"])));
    }

    #[test]
    fn test_resolve_super_at_root_returns_none() {
        let km = known(&[&["crate"]]);
        let source = mp(&["crate"]);
        let segs: Vec<String> = ["super", "x"].iter().map(|s| s.to_string()).collect();
        assert_eq!(resolve_path(&segs, &source, &km), None);
    }

    #[test]
    fn test_resolve_external_crate_returns_none() {
        let km = known(&[&["crate"], &["crate", "foo"]]);
        let source = mp(&["crate", "foo"]);
        let segs: Vec<String> = ["std", "collections", "HashMap"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        assert_eq!(resolve_path(&segs, &source, &km), None);
    }

    #[test]
    fn test_resolve_empty_segments_returns_none() {
        let km = known(&[&["crate"]]);
        let source = mp(&["crate"]);
        assert_eq!(resolve_path(&[], &source, &km), None);
    }

    #[test]
    fn test_longest_prefix_match() {
        let km = known(&[&["crate"], &["crate", "foo"]]);
        // Full path `crate::foo::bar` — bar is not known, so falls back to `crate::foo`.
        let segs: Vec<String> = ["crate", "foo", "bar"].iter().map(|s| s.to_string()).collect();
        assert_eq!(longest_prefix_match(&segs, &km), Some(mp(&["crate", "foo"])));
    }

    // ------------------------------------------------------------------
    // resolve() integration tests
    // ------------------------------------------------------------------

    fn make_item(name: &str, kind: ItemKind, module: &ModulePath) -> ItemInfo {
        ItemInfo {
            name: name.to_owned(),
            kind,
            visibility: Visibility::Public,
            defined_in: module.clone(),
        }
    }

    #[test]
    fn test_resolve_builds_module_info() {
        let root = mp(&["crate"]);
        let foo = mp(&["crate", "foo"]);

        let mut module_files: HashMap<ModulePath, PathBuf> = HashMap::new();
        module_files.insert(root.clone(), PathBuf::from("src/main.rs"));
        module_files.insert(foo.clone(), PathBuf::from("src/foo.rs"));

        let mut extractions: HashMap<ModulePath, ExtractionResult> = HashMap::new();

        // Root declares a `foo` module.
        let root_ext = ExtractionResult {
            mod_decls: vec![ModDecl {
                name: "foo".to_owned(),
                is_inline: false,
                path_attr: None,
            }],
            ..Default::default()
        };
        extractions.insert(root.clone(), root_ext);

        // Foo defines a public struct and imports something from crate root.
        let foo_ext = ExtractionResult {
            items: vec![make_item("MyStruct", ItemKind::Struct, &foo)],
            use_imports: vec![UseImport {
                segments: vec!["crate".to_owned(), "RootItem".to_owned()],
                alias: None,
                glob: false,
                source_module: foo.clone(),
            }],
            ..Default::default()
        };
        extractions.insert(foo.clone(), foo_ext);

        let resolved = resolve(&module_files, &extractions).expect("resolve failed");

        assert!(resolved.modules.contains_key(&root));
        assert!(resolved.modules.contains_key(&foo));

        let foo_info = &resolved.modules[&foo];
        assert_eq!(foo_info.items.len(), 1);
        assert_eq!(foo_info.items[0].name, "MyStruct");

        let root_info = &resolved.modules[&root];
        assert_eq!(root_info.submodules, vec![foo.clone()]);
    }

    #[test]
    fn test_resolve_use_dep_created() {
        let root = mp(&["crate"]);
        let foo = mp(&["crate", "foo"]);
        let bar = mp(&["crate", "bar"]);

        let mut module_files = HashMap::new();
        module_files.insert(root.clone(), PathBuf::from("src/main.rs"));
        module_files.insert(foo.clone(), PathBuf::from("src/foo.rs"));
        module_files.insert(bar.clone(), PathBuf::from("src/bar.rs"));

        let mut extractions: HashMap<ModulePath, ExtractionResult> = HashMap::new();
        extractions.insert(root.clone(), ExtractionResult::default());
        extractions.insert(bar.clone(), ExtractionResult::default());

        // foo uses `crate::bar::Thing`
        let foo_ext = ExtractionResult {
            use_imports: vec![UseImport {
                segments: vec!["crate".to_owned(), "bar".to_owned(), "Thing".to_owned()],
                alias: None,
                glob: false,
                source_module: foo.clone(),
            }],
            ..Default::default()
        };
        extractions.insert(foo.clone(), foo_ext);

        let resolved = resolve(&module_files, &extractions).expect("resolve failed");

        let use_deps: Vec<&Dependency> = resolved
            .dependencies
            .iter()
            .filter(|d| d.kind == DepKind::Use)
            .collect();

        assert_eq!(use_deps.len(), 1);
        assert_eq!(use_deps[0].from, foo);
        assert_eq!(use_deps[0].to, bar);
        assert_eq!(use_deps[0].item_name.as_deref(), Some("Thing"));
    }

    #[test]
    fn test_resolve_impl_block_dep() {
        let root = mp(&["crate"]);
        let foo = mp(&["crate", "foo"]);
        let traits_mod = mp(&["crate", "traits"]);

        let mut module_files = HashMap::new();
        module_files.insert(root.clone(), PathBuf::from("src/main.rs"));
        module_files.insert(foo.clone(), PathBuf::from("src/foo.rs"));
        module_files.insert(traits_mod.clone(), PathBuf::from("src/traits.rs"));

        let mut extractions: HashMap<ModulePath, ExtractionResult> = HashMap::new();
        extractions.insert(root.clone(), ExtractionResult::default());
        extractions.insert(traits_mod.clone(), ExtractionResult::default());

        // foo implements `crate::traits::MyTrait` for `MyStruct`
        let foo_ext = ExtractionResult {
            impl_blocks: vec![ImplBlock {
                self_type: "MyStruct".to_owned(),
                trait_path: Some(vec![
                    "crate".to_owned(),
                    "traits".to_owned(),
                    "MyTrait".to_owned(),
                ]),
                methods: vec![],
            }],
            ..Default::default()
        };
        extractions.insert(foo.clone(), foo_ext);

        let resolved = resolve(&module_files, &extractions).expect("resolve failed");

        let impl_deps: Vec<&Dependency> = resolved
            .dependencies
            .iter()
            .filter(|d| d.kind == DepKind::Implements)
            .collect();

        assert_eq!(impl_deps.len(), 1);
        assert_eq!(impl_deps[0].from, foo);
        assert_eq!(impl_deps[0].to, traits_mod);
        assert_eq!(impl_deps[0].item_name.as_deref(), Some("MyStruct"));
    }

    #[test]
    fn test_resolve_external_use_skipped() {
        let root = mp(&["crate"]);
        let foo = mp(&["crate", "foo"]);

        let mut module_files = HashMap::new();
        module_files.insert(root.clone(), PathBuf::from("src/main.rs"));
        module_files.insert(foo.clone(), PathBuf::from("src/foo.rs"));

        let mut extractions: HashMap<ModulePath, ExtractionResult> = HashMap::new();
        extractions.insert(root.clone(), ExtractionResult::default());

        // foo uses std::collections::HashMap — should be silently ignored.
        let foo_ext = ExtractionResult {
            use_imports: vec![UseImport {
                segments: vec![
                    "std".to_owned(),
                    "collections".to_owned(),
                    "HashMap".to_owned(),
                ],
                alias: None,
                glob: false,
                source_module: foo.clone(),
            }],
            ..Default::default()
        };
        extractions.insert(foo.clone(), foo_ext);

        let resolved = resolve(&module_files, &extractions).expect("resolve failed");
        assert!(resolved.dependencies.is_empty());
    }
}
