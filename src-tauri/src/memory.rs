//! Memoria del servidor de juego: valor por dispositivo (no se sincroniza) y cálculo automático.

use std::sync::OnceLock;

pub const GB: u64 = 1024 * 1024 * 1024;
pub const AUTO_MIN_GB: u32 = 3;
pub const AUTO_MAX_GB: u32 = 8;

/// RAM total del equipo en bytes (se mide una vez).
pub fn total_bytes() -> u64 {
    static T: OnceLock<u64> = OnceLock::new();
    *T.get_or_init(|| {
        let mut s = sysinfo::System::new();
        s.refresh_memory();
        s.total_memory()
    })
}

pub fn total_gb(total: u64) -> u32 {
    (total / GB) as u32
}

/// Automático: la mitad de la RAM, entre 3 y 8 GB, en GB enteros hacia abajo.
pub fn auto_gb(total: u64) -> u32 {
    (((total / 2) / GB) as u32).clamp(AUTO_MIN_GB, AUTO_MAX_GB)
}

/// Valor que realmente se pasa a `-Xmx` (0 o `None` = automático).
pub fn effective_gb(configured: Option<u32>, total: u64) -> u32 {
    match configured {
        Some(n) if n > 0 => n,
        _ => auto_gb(total),
    }
}

/// `-Xms`: no se reserva toda la memoria de golpe.
pub fn xms_gb(xmx: u32) -> u32 {
    xmx.min(2)
}

/// ¿Supera el 75 % de la RAM del equipo?
pub fn over_limit(gb: u32, total: u64) -> bool {
    (gb as u64) * GB * 4 > total * 3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn auto_is_half_clamped() {
        assert_eq!(auto_gb(2 * GB), 3);
        assert_eq!(auto_gb(8 * GB), 4);
        assert_eq!(auto_gb(16 * GB), 8);
        assert_eq!(auto_gb(64 * GB), 8);
        assert_eq!(auto_gb(11 * GB + GB / 2), 5); // 5,75 -> 5
    }

    #[test]
    fn effective_and_limits() {
        assert_eq!(effective_gb(None, 16 * GB), 8);
        assert_eq!(effective_gb(Some(0), 16 * GB), 8);
        assert_eq!(effective_gb(Some(6), 16 * GB), 6);
        assert_eq!(xms_gb(1), 1);
        assert_eq!(xms_gb(6), 2);
        assert!(!over_limit(12, 16 * GB));
        assert!(over_limit(13, 16 * GB));
    }
}
