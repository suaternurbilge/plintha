use serde::{Deserialize, Serialize};
use std::fs;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HardwareTier {
    Tier1,
    Tier2,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HardwareInfo {
    pub tier: HardwareTier,
    pub board: String,
    pub arch: String,
    pub neural_warning: Option<String>,
}

pub fn detect_hardware() -> HardwareInfo {
    let arch = std::env::consts::ARCH.to_string();
    let board = fs::read_to_string("/proc/device-tree/model")
        .ok()
        .map(|s| s.trim_matches('\0').trim().to_string())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{} ({arch})", std::env::consts::OS));

    classify_board(&board, &arch)
}

pub fn classify_board(board: &str, arch: &str) -> HardwareInfo {
    let is_tier2 = board.starts_with("Raspberry Pi Zero 2")
        || board.starts_with("Raspberry Pi 3")
        || board.contains("Orange Pi Zero")
        || board.contains("H618");

    if is_tier2 {
        HardwareInfo {
            tier: HardwareTier::Tier2,
            board: board.to_string(),
            arch: arch.to_string(),
            neural_warning: Some(
                "Tier 2 (Cortex-A53) detected: 48 kHz and a single neural module recommended. Monitor xruns.".into(),
            ),
        }
    } else {
        HardwareInfo {
            tier: HardwareTier::Tier1,
            board: board.to_string(),
            arch: arch.to_string(),
            neural_warning: None,
        }
    }
}
