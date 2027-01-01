//! The two documents that go outside: what customers may ask, and what staff may.
//!
//! Each service writes a document of its own (`generated/openapi/*.json`), which our screens' types are made of, and the
//! two are made of those. An operation goes to whom its door lets in, so nobody writes down which of the two it is in.

use std::{
    collections::{BTreeMap, BTreeSet},
    path::Path,
};

use anyhow::{bail, ensure, Context as _};
use serde_json::{json, Map, Value};
use utoipa::openapi::{Info, OpenApi, Paths};

/// What an item of `paths` holds operations under.
const METHODS: [&str; 8] = [
    "get", "put", "post", "delete", "options", "head", "patch", "trace",
];

/// Whom a document that goes outside is for.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Reader {
    /// Anyone, and members.
    Customers,
    /// Staff.
    Staff,
}

impl Reader {
    /// Both.
    pub const ALL: [Self; 2] = [Self::Customers, Self::Staff];

    /// Where the document lies, from the folder of the services' documents.
    #[must_use]
    pub const fn file(self) -> &'static str {
        match self {
            Self::Customers => "published/customer.v1.json",
            Self::Staff => "published/staff.v1.json",
        }
    }

    const fn title(self) -> &'static str {
        match self {
            Self::Customers => "Perfectory API",
            Self::Staff => "Perfectory staff API",
        }
    }
}

/// The services' documents in `folder`, by their files' names.
///
/// # Errors
/// The folder or a document in it does not read.
pub fn services_in(folder: &Path) -> anyhow::Result<BTreeMap<String, Value>> {
    let mut services = BTreeMap::new();
    for entry in std::fs::read_dir(folder).with_context(|| folder.display().to_string())? {
        let path = entry?.path();
        if path.extension().is_some_and(|kind| kind == "json") {
            let name = path.file_name().unwrap_or_default().to_string_lossy();
            let document = serde_json::from_slice(&std::fs::read(&path)?)
                .with_context(|| path.display().to_string())?;
            services.insert(name.into_owned(), document);
        }
    }
    Ok(services)
}

/// The one document of what `services` answer `reader`, with the schemas that names.
///
/// # Errors
/// An operation says no door or one of both readers, two services answer one address, or two schemas of one name differ:
/// [`OpenApi::merge_from`] would keep the first without a word.
pub fn joined(services: &BTreeMap<String, Value>, reader: Reader) -> anyhow::Result<Value> {
    let mut document = OpenApi::new(Info::new(reader.title(), "1"), Paths::new());
    let mut schemas = Map::new();
    let mut schemes = Map::new();
    let mut answered = BTreeSet::new();
    let mut taken = |service: &Value| -> anyhow::Result<OpenApi> {
        let part = part(service, reader)?;
        for (path, item) in entries(&part["paths"]) {
            for method in METHODS.iter().filter(|method| item.get(method).is_some()) {
                ensure!(
                    answered.insert((path.clone(), *method)),
                    "another service answers {method} {path} too"
                );
            }
        }
        let named = reached(&part["paths"], &service["components"]["schemas"])?;
        gather(&mut schemas, &named)?;
        gather(
            &mut schemes,
            entries(&part["components"]["securitySchemes"]),
        )?;
        read(&part)
    };
    for (name, service) in services {
        document = document.merge_from(taken(service).with_context(|| name.clone())?);
    }
    let mut document = serde_json::to_value(document)?;
    // Apart from the merge: a contract's schema says more than utoipa's types hold.
    document["components"]["schemas"] = schemas.into();
    Ok(document)
}

/// What of `service`'s document is for `reader`, without its schemas.
fn part(service: &Value, reader: Reader) -> anyhow::Result<Value> {
    let mut paths = Map::new();
    let mut schemes = Map::new();
    for (path, item) in entries(&service["paths"]) {
        let mut item = item.as_object().context("a path is no object")?.clone();
        for method in METHODS {
            let Some(operation) = item.get_mut(method) else {
                continue;
            };
            let asked = operation
                .get("security")
                .or_else(|| service.get("security"));
            let asked = asked.cloned().unwrap_or_default();
            if let_in(path, &asked).with_context(|| format!("{method} {path}"))? != Some(reader) {
                item.remove(method);
                continue;
            }
            for scheme in named(&asked) {
                let says = &service["components"]["securitySchemes"][scheme];
                schemes.insert(scheme.clone(), says.clone());
            }
            operation["security"] = asked;
        }
        if !METHODS.iter().any(|method| item.contains_key(*method)) {
            continue;
        }
        // Each service's own: one document has the paths of several.
        if let Some(servers) = service.get("servers") {
            item.insert("servers".to_owned(), servers.clone());
        }
        paths.insert(path.clone(), item.into());
    }
    let mut components = Map::new();
    if !schemes.is_empty() {
        components.insert("securitySchemes".to_owned(), schemes.into());
    }
    Ok(json!({
        "openapi": "3.1.0",
        "info": { "title": reader.title(), "version": "1" },
        "paths": paths,
        "components": components,
    }))
}

/// `part` as utoipa holds it.
fn read(part: &Value) -> anyhow::Result<OpenApi> {
    let document: OpenApi = serde_json::from_value(part.clone())?;
    let held = serde_json::to_value(&document)?;
    for (path, item) in entries(&part["paths"]) {
        ensure!(
            held["paths"][path] == *item,
            "utoipa does not hold all that {path} says"
        );
    }
    Ok(document)
}

/// Whom the door that asks `security` at `path` lets in; `None` when that is no one outside.
fn let_in(path: &str, security: &Value) -> anyhow::Result<Option<Reader>> {
    if security.is_null() {
        // shortcut: the staff data service's health, until it is behind the shell, which has every route say its door.
        ensure!(["/healthz", "/readyz"].contains(&path), "it says no door");
        return Ok(None);
    }
    let mut readers = Vec::new();
    for scheme in named(security) {
        readers.push(match scheme.as_str() {
            "memberToken" | "memberPass" => Some(Reader::Customers),
            // shortcut: the last three are the staff data service's own, until it is behind the shell.
            "staffToken" | "bearerAuth" | "data_catalog_staff_bearer" | "lineage_staff_bearer" => {
                Some(Reader::Staff)
            }
            "serviceSecret" => None,
            _ => bail!("no one knows whom {scheme} lets in"),
        });
    }
    readers.dedup();
    match readers.as_slice() {
        // It asks nothing of a caller.
        [] => Ok(Some(Reader::Customers)),
        [reader] => Ok(*reader),
        _ => bail!("it lets in more than one document's readers"),
    }
}

/// The schemes `security` names.
fn named(security: &Value) -> impl Iterator<Item = &String> {
    let asked = security.as_array().into_iter().flatten();
    asked.filter_map(Value::as_object).flat_map(Map::keys)
}

/// Those of `schemas` that `paths` name, and those they name.
fn reached(paths: &Value, schemas: &Value) -> anyhow::Result<Map<String, Value>> {
    let mut found = Map::new();
    let mut waiting = Vec::new();
    references(paths, &mut waiting);
    while let Some(name) = waiting.pop() {
        if found.contains_key(&name) {
            continue;
        }
        let schema = schemas.get(&name);
        let schema = schema.with_context(|| format!("it names {name} and has no such schema"))?;
        references(schema, &mut waiting);
        found.insert(name, schema.clone());
    }
    Ok(found)
}

/// Adds the names of the schemas `value` refers to.
fn references(value: &Value, names: &mut Vec<String>) {
    match value {
        Value::Object(map) => {
            if let Some(Value::String(reference)) = map.get("$ref") {
                let inside = reference.strip_prefix("#/components/schemas/");
                // One may name a part of a schema: `Thing/properties/kind`.
                let name = inside.and_then(|inside| inside.split('/').next());
                names.push(name.unwrap_or(reference).to_owned());
            }
            map.values().for_each(|value| references(value, names));
        }
        Value::Array(items) => items.iter().for_each(|value| references(value, names)),
        _ => {}
    }
}

/// Adds `more` to what is `held` under their names.
fn gather<'a>(
    held: &mut Map<String, Value>,
    more: impl IntoIterator<Item = (&'a String, &'a Value)>,
) -> anyhow::Result<()> {
    for (name, value) in more {
        let first = held.entry(name.clone()).or_insert_with(|| value.clone());
        ensure!(
            first == value,
            "{name} is not what an earlier service means by it: one of the two takes another name"
        );
    }
    Ok(())
}

/// What the object `value` holds; nothing when it is none.
fn entries(value: &Value) -> impl Iterator<Item = (&String, &Value)> {
    value.as_object().into_iter().flatten()
}
