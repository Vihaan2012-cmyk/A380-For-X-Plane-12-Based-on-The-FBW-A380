use serde::Deserialize;
use std::collections::BTreeMap;

pub const LB_PER_KG: f64 = 1.0 / 0.45359237;

/// The setting behind Settings > Aircraft > Weight unit.
pub const WEIGHT_UNIT_KEY: &str = "EFB_PREFERRED_WEIGHT_UNIT";

/// The unit the EFB shows and takes weights in. The aircraft's own figures stay in kg.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum WeightUnit {
    #[default]
    Kg,
    Lb,
}

impl WeightUnit {
    pub fn of(setting: &str) -> Self {
        if setting == "lb" { Self::Lb } else { Self::Kg }
    }

    pub fn from_settings(settings: &BTreeMap<String, String>) -> Self {
        Self::of(settings.get(WEIGHT_UNIT_KEY).map_or("", String::as_str))
    }

    fn per_kg(self) -> f64 {
        match self {
            Self::Kg => 1.0,
            Self::Lb => LB_PER_KG,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Kg => "kg",
            Self::Lb => "lb",
        }
    }

    /// The unit of a whole aircraft's weight: tonnes, or thousands of pounds.
    pub fn large_name(self) -> &'static str {
        match self {
            Self::Kg => "t",
            Self::Lb => "klb",
        }
    }

    /// Kilograms in this unit; tonnes in its large one.
    pub fn show(self, metric: f64) -> f64 {
        metric * self.per_kg()
    }

    /// This unit in kilograms; its large one in tonnes.
    pub fn metric(self, shown: f64) -> f64 {
        shown / self.per_kg()
    }

    /// `12.3 t` or `27.1 klb`.
    pub fn large(self, kg: f64) -> String {
        format!("{:.1} {}", self.show(kg / 1000.0), self.large_name())
    }

    /// A field holding tonnes as this unit shows it. What is not a number stays as typed.
    pub fn show_field(self, tonnes: &str) -> String {
        self.convert_field(tonnes, |v| self.show(v), 10.0)
    }

    /// What was typed into such a field, as tonnes; fine enough to read back as typed.
    pub fn metric_field(self, typed: &str) -> String {
        self.convert_field(typed, |v| self.metric(v), 1000.0)
    }

    fn convert_field(self, text: &str, to: impl Fn(f64) -> f64, precision: f64) -> String {
        match text.trim().replacen(',', ".", 1).parse::<f64>() {
            Ok(v) if self != Self::Kg && v.is_finite() => format!("{}", (to(v) * precision).round() / precision),
            _ => text.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_typed_weight_reads_back_as_typed() {
        let lb = WeightUnit::Lb;
        for typed in ["878.9", "1124.4", "661.4", "870"] {
            assert_eq!(lb.show_field(&lb.metric_field(typed)), typed);
        }
        assert_eq!(lb.metric_field("870"), "394.625");
        assert_eq!((lb.show_field(""), lb.metric_field("abc")), (String::new(), "abc".to_string()));
        assert_eq!(WeightUnit::Kg.metric_field("394,6"), "394,6");
    }

    #[test]
    fn large_weights_name_their_unit() {
        assert_eq!(WeightUnit::Kg.large(62_005.0), "62.0 t");
        assert_eq!(WeightUnit::Lb.large(62_005.0), "136.7 klb");
    }
}
