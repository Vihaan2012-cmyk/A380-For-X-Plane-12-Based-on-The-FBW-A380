//! Every area's registration in one place, shared by the X-Plane plugin
//! and the MSFS systems module (`crates/deep_systems`).

/// Every area's failures, components and ECAM alerts in one registry.
pub fn registry() -> super::api::Registry {
    let mut r = super::api::Registry::default();
    super::apu::registry::register(&mut r);
    super::autoflight::registry::register(&mut r);
    super::avionics_network::registry::register(&mut r);
    super::breakers::registry::register(&mut r);
    super::cabin::registry::register(&mut r);
    super::communications::registry::register(&mut r);
    super::electrical::registry::register(&mut r);
    super::engine_accessories::registry::register(&mut r);
    super::environment::registry::register(&mut r);
    super::fire_ice::registry::register(&mut r);
    super::flight_controls::registry::register(&mut r);
    super::fuel::registry::register(&mut r);
    super::gear_structure::registry::register(&mut r);
    super::hydraulics::registry::register(&mut r);
    super::integration::registry::register(&mut r);
    super::oxygen::registry::register(&mut r);
    super::pneumatic_ducts::registry::register(&mut r);
    super::sensors::registry::register(&mut r);
    super::thermal_zones::registry::register(&mut r);
    super::wiring::registry::register(&mut r);
    // One flight-deck warning, one catalogue entry: an area that models a
    // further cause for an alert another area owns, or another side of a
    // component another area owns, registers a contribution instead of a
    // second copy, and this folds them in. Nothing may read the registry
    // before it runs.
    r.resolve();
    r
}

#[cfg(test)]
mod gap_dump {
    #[test]
    #[ignore]
    fn dump_counts() {
        let r = super::registry();
        println!("COUNTS deep_registered {}", r.failures.len());
        println!("COUNTS fbw {} computers {} extra {}", crate::failures::a380_failures().len(), crate::failures::COMPUTER_FAILURES.len(), crate::failures::extra::extra_failures().len());
        println!("COUNTS all_ids {}", crate::failures::all_ids().len());
        let mut per: std::collections::BTreeMap<u64, usize> = std::collections::BTreeMap::new();
        for id in crate::failures::all_ids() {
            *per.entry(crate::study::failures::ata_of(id)).or_default() += 1;
        }
        for (ata, n) in &per {
            println!("ATA {ata} {n}");
        }
    }

    /// Dumps every failure's model field, to find modelled faults with no failure of their own.
    #[test]
    #[ignore]
    fn dump_model_fields() {
        let r = super::registry();
        let mut out = String::new();
        for f in &r.failures {
            out.push_str(&format!("{}\t{}\t{}\t{}\t{}\n", f.ata, f.id, f.component, f.name, f.model_field));
        }
        std::fs::write(std::env::var("GAP_OUT").unwrap_or_else(|_| "model_fields.tsv".into()), out).unwrap();
    }
}
