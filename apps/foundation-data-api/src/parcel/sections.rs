//! What each section of a parcel says, as the specification tells it: in the words of the section's dataset folder
//! (`datasets/parcel/<section>`), which the values are held to when they are made.
//!
//! The routes answer a section without reading it, so they have no type of their own for what it says, and a field's
//! name, unit and choices are written in one place.

use anyhow::Context as _;
use foundation_publisher_silver::{dataset_folders, dataset_stage::DocumentFile};
use serde_json::{json, Map, Value};

/// The schema the routes declare of a section, whatever it says.
const ANY: &str = "Section";

/// Puts the schema of each section in the place of [`ANY`]'s.
///
/// # Errors
/// `document` declares no section where one is answered.
pub fn describe(document: &mut Value) -> anyhow::Result<()> {
    let schemas = document["components"]["schemas"].as_object_mut();
    let schemas = schemas.context("the document has no schemas")?;
    let any = schemas.remove(ANY).context("no route answers a section")?;
    let (mut together, mut apart) = (Map::new(), Vec::new());
    for (name, stage) in dataset_folders::sections("parcel")? {
        let (section, component) = (stage.section(), component(name));
        let mut schema = any.clone();
        schema["title"] = section.title.clone().into();
        let fields = schema["properties"].as_object_mut();
        let fields = fields.context("a section has no fields")?;
        let value = match section.file {
            // A document is one building's, and the parcel's are answered together.
            DocumentFile::UnitPrice => json!({ "type": "array", "items": section.value }),
            _ => section.value.clone(),
        };
        fields.insert("value".to_owned(), value);
        if section.other_sources.is_empty() {
            fields.remove("source");
        }
        let to = json!({ "$ref": format!("#/components/schemas/{component}") });
        schemas.insert(component, schema);
        match section.file {
            DocumentFile::Slow | DocumentFile::Daily => {
                together.insert(name.to_owned(), to);
            }
            DocumentFile::Unit => apart.push(("/v1/parcels/{asked}/units", to)),
            DocumentFile::UnitPrice => apart.push(("/v1/parcels/{asked}/unit-prices", to)),
        }
    }
    let sections = schemas
        .get_mut("Parcel")
        .and_then(|parcel| parcel["properties"]["sections"].as_object_mut())
        .context("a parcel has no sections")?;
    sections.retain(|said, _| ["type", "description"].contains(&said.as_str()));
    sections.insert("properties".to_owned(), together.into());
    for (path, to) in apart {
        let answer = &mut document["paths"][path]["get"]["responses"]["200"]["content"];
        let answer = answer["application/json"].as_object_mut();
        answer
            .with_context(|| format!("{path} answers nothing"))?
            .insert("schema".to_owned(), to);
    }
    Ok(())
}

/// The name of the schema of the section `name`: `CourtAuctionSection` of `court_auction`.
fn component(name: &str) -> String {
    let words = name.split('_').map(|word| {
        let (first, rest) = word.split_at(1);
        first.to_uppercase() + rest
    });
    words.collect::<String>() + ANY
}

#[cfg(test)]
mod tests {
    use serde_json::{json, Value};

    /// Every `$ref` of `node`.
    fn named<'a>(node: &'a Value, into: &mut Vec<&'a str>) {
        match node {
            Value::Object(fields) => {
                into.extend(fields.get("$ref").and_then(Value::as_str));
                fields.values().for_each(|each| named(each, into));
            }
            Value::Array(items) => items.iter().for_each(|each| named(each, into)),
            _ => {}
        }
    }

    #[test]
    fn a_section_is_told_as_its_folder_says_it() -> anyhow::Result<()> {
        let document = crate::openapi_document()?;
        let schemas = &document["components"]["schemas"];
        assert_eq!(
            schemas["Parcel"]["properties"]["sections"]["properties"]["energy"],
            json!({ "$ref": "#/components/schemas/EnergySection" })
        );
        let energy = &schemas["EnergySection"];
        assert_eq!(energy["title"], "에너지");
        let month = &energy["properties"]["value"]["properties"]["months"]["items"];
        assert_eq!(month["properties"]["electricity_usage"]["x-unit"], "kWh");
        assert_eq!(
            month["required"],
            json!(["electricity_usage", "gas_usage", "use_ym"])
        );
        // Only a section two sources give says which of them its value is from.
        assert!(energy["properties"].get("source").is_none());
        assert!(schemas["OwnershipSection"]["properties"]["source"].is_object());
        let prices = &schemas["UnitPricesSection"]["properties"]["value"];
        assert_eq!(
            prices["items"]["required"],
            json!(["register_pk", "units"]),
            "a list of buildings"
        );

        let mut names = Vec::new();
        named(&document, &mut names);
        assert!(names.contains(&"#/components/schemas/UnitsSection"));
        assert!(names.contains(&"#/components/schemas/UnitPricesSection"));
        for name in names {
            let component = name.trim_start_matches("#/components/schemas/");
            assert!(schemas.get(component).is_some(), "nothing is called {name}");
        }
        Ok(())
    }
}
