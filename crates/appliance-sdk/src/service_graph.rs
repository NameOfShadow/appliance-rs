use crate::SpecError;
use std::collections::{BTreeMap, BTreeSet};

/// Returns stable batches of service indices, with every dependency in an earlier batch.
pub fn dependency_layers<'a>(
    services: impl IntoIterator<Item = (&'a str, &'a [String])>,
) -> Result<Vec<Vec<usize>>, SpecError> {
    let services: Vec<_> = services.into_iter().collect();
    let mut names = BTreeMap::new();
    for (index, (name, _)) in services.iter().enumerate() {
        if names.insert(*name, index).is_some() {
            return Err(SpecError::new(format!("duplicate service {name}")));
        }
    }
    let mut dependents = vec![Vec::new(); services.len()];
    let mut remaining = vec![0; services.len()];
    for (index, (name, dependencies)) in services.iter().enumerate() {
        let mut unique = BTreeSet::new();
        for dependency in *dependencies {
            let target = names.get(dependency.as_str()).ok_or_else(|| {
                SpecError::new(format!(
                    "service {name} depends on unknown service {dependency}"
                ))
            })?;
            if !unique.insert(target) {
                return Err(SpecError::new(format!(
                    "service {name} repeats dependency {dependency}"
                )));
            }
            dependents[*target].push(index);
            remaining[index] += 1;
        }
    }
    let mut batch: Vec<_> = (0..services.len())
        .filter(|index| remaining[*index] == 0)
        .collect();
    let mut layers = Vec::new();
    while !batch.is_empty() {
        let mut next = Vec::new();
        for index in &batch {
            for dependent in &dependents[*index] {
                remaining[*dependent] -= 1;
                if remaining[*dependent] == 0 {
                    next.push(*dependent);
                }
            }
        }
        layers.push(batch);
        next.sort_unstable();
        batch = next;
    }
    if let Some(index) = remaining.iter().position(|count| *count != 0) {
        return Err(SpecError::new(format!(
            "service dependency cycle blocks {}",
            services[index].0
        )));
    }
    Ok(layers)
}
