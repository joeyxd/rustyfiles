pub fn tr(es: &'static str, en: &'static str) -> &'static str {
    for_code(crate::i18n::active().code(), es, en)
}

fn for_code(code: &str, es: &'static str, en: &'static str) -> &'static str {
    if code.starts_with("es") { es } else { en }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spanish_codes_use_spanish_and_other_codes_use_english() {
        for code in ["es", "es-ES", "es-MX"] {
            assert_eq!(for_code(code, "Funciones", "Features"), "Funciones");
        }
        for code in ["en", "en-US", "tr", "de-DE"] {
            assert_eq!(for_code(code, "Funciones", "Features"), "Features");
        }
    }
}
