//! Hardware detection and adaptive model tiering.

use sysinfo::System;

/// A snapshot of the device's inference-relevant capabilities.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HardwareProfile {
    /// Total system RAM, in megabytes.
    pub ram_mb: u64,
    /// RAM the OS reports as available now, in megabytes. Ember needs
    /// [`MIN_AVAILABLE_RAM_MB`] of it to load the bundled model (`AC-AI-12`).
    pub available_ram_mb: u64,
    /// Dedicated GPU VRAM, in megabytes (0 if unknown/none).
    pub vram_mb: u64,
    /// Whether a neural processing unit is present.
    pub has_npu: bool,
}

impl HardwareProfile {
    /// Detect the current device's profile.
    ///
    /// RAM is read from the OS; VRAM and NPU detection are platform-specific and
    /// reported best-effort (callers may override via [`select_tier`] inputs).
    pub fn detect() -> Self {
        let mut sys = System::new();
        sys.refresh_memory();
        let ram_mb = sys.total_memory() / (1024 * 1024);
        let available_ram_mb = sys.available_memory() / (1024 * 1024);
        Self {
            ram_mb,
            available_ram_mb,
            vram_mb: 0,
            has_npu: false,
        }
    }
}

/// The selectable on-device model tiers.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ModelTier {
    /// Phi-3-mini (quantised), the light tier for constrained hardware.
    Phi3Mini,
    /// Nemotron Nano, the capable tier (supports a thinking budget).
    NemotronNano,
}

impl ModelTier {
    /// A human-readable model name.
    pub fn name(self) -> &'static str {
        match self {
            Self::Phi3Mini => "Phi-3-mini (Q4)",
            Self::NemotronNano => "Nemotron Nano",
        }
    }

    /// Whether this tier's model ships with the desktop installer.
    ///
    /// Only Phi-3 mini is bundled (ADR-HS-009). Nemotron Nano's NVIDIA Open
    /// Model License is not OSI-approved, so it has no install path in v1.0.
    pub fn is_bundled(self) -> bool {
        matches!(self, Self::Phi3Mini)
    }

    /// A hint for the GGUF weights file to load.
    pub fn gguf_hint(self) -> &'static str {
        match self {
            Self::Phi3Mini => "Phi-3-mini-4k-instruct-q4.gguf",
            Self::NemotronNano => "nemotron-nano.gguf",
        }
    }

    /// Whether this tier supports an explicit thinking budget.
    pub fn supports_thinking(self) -> bool {
        matches!(self, Self::NemotronNano)
    }

    /// A stable lower-case identifier for the tier (for the binding surface).
    pub fn id(self) -> &'static str {
        match self {
            Self::Phi3Mini => "phi3_mini",
            Self::NemotronNano => "nemotron_nano",
        }
    }

    /// The minimum system RAM (MB) this tier needs to run comfortably.
    ///
    /// Used by mobile clients to keep within memory constraints and to decide
    /// whether a heavier tier is even offerable on the device (`AC-MOB-2`).
    pub fn min_ram_mb(self) -> u64 {
        match self {
            // Phi-3-mini (Q4) is the smallest viable tier, the mobile default.
            Self::Phi3Mini => 4_000,
            Self::NemotronNano => CAPABLE_RAM_MB,
        }
    }

    /// Whether this is the default tier on memory-constrained mobile devices.
    ///
    /// Mobile defaults to the smallest viable Phi tier; heavier tiers are an
    /// explicit, Wi-Fi-gated opt-in download (`AC-MOB-2`).
    pub fn is_mobile_default(self) -> bool {
        matches!(self, Self::Phi3Mini)
    }

    /// Every selectable tier, smallest first.
    pub fn all() -> [ModelTier; 2] {
        [Self::Phi3Mini, Self::NemotronNano]
    }
}

/// RAM (MB) the Nemotron Nano tier needs, for mobile offerability (`AC-MOB-2`).
const CAPABLE_RAM_MB: u64 = 16_000;

/// Available RAM (MB) below which Ember does not load the bundled model.
///
/// Phi-3 mini Q4 maps about 2.4 GB of weights and needs working memory for a
/// 4k context; 6 GB free leaves the rest of the suite room to run (`AC-AI-12`).
pub const MIN_AVAILABLE_RAM_MB: u64 = 6 * 1024;

/// Select a model tier for the given hardware profile.
///
/// Returns only bundled tiers: Phi-3 mini on every device, until a Nemotron
/// install path exists (ADR-HS-009 records this AC-AI-2 scope change). Whether
/// the device can run it at all is [`memory_shortfall`]'s question.
pub fn select_tier(_profile: &HardwareProfile) -> ModelTier {
    ModelTier::Phi3Mini
}

/// If the device has too little free memory for the bundled model, the
/// user-facing message that names the requirement; otherwise `None`.
pub fn memory_shortfall(profile: &HardwareProfile) -> Option<String> {
    if profile.available_ram_mb >= MIN_AVAILABLE_RAM_MB {
        return None;
    }
    Some(format!(
        "Ember needs at least 6 GB of free memory to run on this device, and {} is free now. \
         Close other apps and restart Hearth Suite to try again.",
        gigabytes(profile.available_ram_mb)
    ))
}

#[allow(clippy::cast_precision_loss)] // display only; RAM sizes are far below 2^52
fn gigabytes(mb: u64) -> String {
    format!("{:.1} GB", mb as f64 / 1024.0)
}
