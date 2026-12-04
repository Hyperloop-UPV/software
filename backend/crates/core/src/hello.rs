//! Módulo de ejemplo, sin ninguna lógica real del backend.
//!
//! Muestra las cuatro cosas que todo módulo de `software-core` debe tener:
//!
//! 1. Documentación (`//!` para el módulo, `///` para cada función pública).
//! 2. Trazas con `tracing`, a nivel `debug` porque este código no decide
//!    nada por sí mismo (ver `LOGGING.md`, en la raíz del workspace).
//! 3. Tests unitarios, en un `mod tests` al final del archivo.
//! 4. Un ejemplo en la documentación que se ejecuta como test (doc-test).

use tracing::debug;

/// Suma dos números enteros.
///
/// # Ejemplos
///
/// ```
/// use software_core::hello::suma;
///
/// assert_eq!(suma(2, 3), 5);
/// assert_eq!(suma(-2, 3), 1);
/// ```
pub fn suma(a: i64, b: i64) -> i64 {
    let resultado = a + b;
    debug!(a, b, resultado, "suma calculada");
    resultado
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn suma_dos_positivos() {
        assert_eq!(suma(2, 3), 5);
    }

    #[test]
    fn suma_con_negativos() {
        assert_eq!(suma(-2, 3), 1);
    }

    #[test]
    fn suma_con_cero_es_identidad() {
        assert_eq!(suma(42, 0), 42);
    }
}
