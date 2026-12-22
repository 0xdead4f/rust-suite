use std::fmt;

/// The attack strategies and how they consume payload sets.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AttackType {
    #[default]
    Sniper,
    BatteringRam,
    Pitchfork,
    ClusterBomb,
}

impl AttackType {
    pub fn label(self) -> &'static str {
        match self {
            AttackType::Sniper => "Sniper attack",
            AttackType::BatteringRam => "Battering ram attack",
            AttackType::Pitchfork => "Pitchfork attack",
            AttackType::ClusterBomb => "Cluster bomb attack",
        }
    }

    /// As an attack configuration stores it.
    pub fn name(self) -> &'static str {
        match self {
            AttackType::Sniper => "SNIPER",
            AttackType::BatteringRam => "BATTERING_RAM",
            AttackType::Pitchfork => "PITCHFORK",
            AttackType::ClusterBomb => "CLUSTER_BOMB",
        }
    }

    pub fn value_of(name: &str) -> Option<AttackType> {
        Self::ordered().into_iter().find(|t| t.name() == name)
    }

    pub fn set_count(self, positions: i32) -> i32 {
        if matches!(self, AttackType::Pitchfork | AttackType::ClusterBomb) { positions.max(1) } else { 1 }
    }

    /// The cluster-bomb product saturates.
    pub fn request_count(self, positions: i32, sizes: &[i32]) -> i64 {
        let Some(&first) = sizes.first() else { return 0 };
        let used = || sizes.iter().take(positions.max(0) as usize).map(|&n| non_neg(n));
        match self {
            AttackType::Sniper => i64::from(positions) * non_neg(first),
            AttackType::BatteringRam => non_neg(first),
            AttackType::Pitchfork => used().min().unwrap_or(0),
            AttackType::ClusterBomb => used().fold(1i64, i64::saturating_mul),
        }
    }

    pub fn ordered() -> [AttackType; 4] {
        [AttackType::Sniper, AttackType::BatteringRam, AttackType::Pitchfork, AttackType::ClusterBomb]
    }
}

fn non_neg(n: i32) -> i64 {
    i64::from(n.max(0))
}

impl fmt::Display for AttackType {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.label())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_counts_follow_the_attack_type() {
        assert_eq!(AttackType::Sniper.request_count(3, &[10]), 30);
        assert_eq!(AttackType::BatteringRam.request_count(3, &[10]), 10);
        assert_eq!(AttackType::Pitchfork.request_count(2, &[10, 4, 1]), 4);
        assert_eq!(AttackType::Pitchfork.request_count(0, &[10]), 0);
        assert_eq!(AttackType::ClusterBomb.request_count(2, &[10, 4, 7]), 40);
        assert_eq!(AttackType::ClusterBomb.request_count(2, &[-3, 4]), 0);
        assert_eq!(AttackType::Sniper.request_count(2, &[]), 0);
        assert_eq!(AttackType::Pitchfork.set_count(0), 1);
        assert_eq!(AttackType::ClusterBomb.set_count(3), 3);
        assert_eq!(AttackType::BatteringRam.set_count(3), 1);
        assert_eq!(AttackType::value_of("CLUSTER_BOMB"), Some(AttackType::ClusterBomb));
        assert_eq!(AttackType::value_of("sniper"), None);
    }
}
