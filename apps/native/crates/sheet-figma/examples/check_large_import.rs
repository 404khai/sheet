use sheet_model::{Document, Transaction};
use std::{collections::BTreeMap, path::Path, time::Instant};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    for path in std::env::args().skip(1) {
        let started = Instant::now();
        let import = sheet_figma::from_path(Path::new(&path))?;
        eprintln!("{path}: decoded in {:?}", started.elapsed());
        let sources = import
            .images()
            .map(|(id, _)| (id.to_owned(), format!("asset:{id}")))
            .collect::<BTreeMap<_, _>>();
        let doc = Document::empty("large-import-check", "Large import check", 1.0);
        let plan = import.plan(&doc, sheet_figma::Placement::Pages, &sources)?;
        eprintln!(
            "planned {} layers, {} operations, {} warnings in {:?}",
            plan.layer_count,
            plan.operations.len(),
            plan.warnings.len(),
            started.elapsed()
        );
        for warning in &plan.warnings {
            if warning.contains("nodes")
                || warning.contains("library is full")
                || warning.contains("could not fit")
            {
                eprintln!("{warning}");
            }
        }
        let applied = doc.apply(&Transaction::new("Large import check", plan.operations))?;
        let doc = applied.document;
        eprintln!("applied {} nodes in {:?}", doc.nodes.len(), started.elapsed());
        let reopened = Document::parse(&doc.to_json())?;
        assert_eq!(reopened, doc);
        eprintln!(
            "PASS: {} nodes, {} components, {} instances; applied and JSON round-tripped in {:?}",
            doc.nodes.len(),
            doc.components.len(),
            doc.instances.len(),
            started.elapsed()
        );
    }
    Ok(())
}
