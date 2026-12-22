//! nx: Spanish for the texts upstream added and has not put into its own Spanish yet (without it they show in English). Upstream's
//! files are not touched: `scripts/` writes them anew. Once upstream has a text of its own, that one is shown and the test below asks for the
//! line here to go. Not listed: the texts of what Nitro leaves out (its Dock, desktop, updates, What's new: rf-app nx_product.rs).

/// The Turkish source text (the key, as in i18n_en.rs) and its Spanish.
const ES: &[(&str, &str)] = &[
    (
        "Total Commander tuşlarında oklar işaretleri kaldırsın",
        "Las flechas quitan las marcas (teclas de Total Commander)",
    ),
    (
        "Ctrl basılı değilken oklar, Home/End ve Page Up/Down imleci taşırken tüm işaretleri ve seçimi kaldırır. Ctrl ile imleç işaretlere dokunmadan gider, Shift seçimi genişletir; Insert, Boşluk ve * işaretlemeye devam eder. Total Commander tuşları açıkken çalışır.",
        "Sin Ctrl, las flechas, Inicio/Fin y Re Pág/Av Pág quitan todas las marcas y la selección al mover el cursor. Con Ctrl, el cursor se mueve y las marcas quedan; Shift extiende la selección; Insert, Espacio y * siguen marcando. Funciona mientras las teclas de Total Commander estén activadas.",
    ),
    (
        "Bulut kotası için Google One’a bakın",
        "Consulta el espacio en la nube en Google One",
    ),
    (
        "Liste gruplara ayrılınca araç çubuğunun sağında görünür",
        "Aparece a la derecha de la barra cuando la lista está en grupos",
    ),
    (
        "Sağdan sola yerleşim yeni: bazı yerler henüz soldan sağa okunabilir.",
        "El diseño de derecha a izquierda es nuevo: algunas partes todavía pueden leerse de izquierda a derecha.",
    ),
];

/// Our texts for a locale by the id of their key: only the two Spanish ones have any.
pub(crate) fn texts(locale: &str) -> impl Iterator<Item = (u32, &'static str)> + use<> {
    let ours = if locale.starts_with("es") { ES } else { &[] };
    ours.iter().map(|&(key, es)| (crate::key_id(key), es))
}

#[cfg(test)]
mod tests {
    use super::ES;
    use crate::{EN, LOCALES, inflate, key_id, table};

    #[test]
    fn our_spanish_fills_only_what_upstream_lacks() {
        for (i, (code, packed)) in LOCALES.iter().enumerate().filter(|(_, l)| l.0.starts_with("es")) {
            let theirs: std::collections::HashMap<String, String> = serde_json::from_str(&inflate(packed)).unwrap();
            let shown = table(i as u16).unwrap();
            for (key, es) in ES {
                assert!(EN.contains_key(key), "no longer a text of the program: {key}");
                assert!(!theirs.contains_key(&format!("{:08x}", key_id(key))), "{code} has its own now, ours can go: {key}");
                assert_eq!(shown.get(&key_id(key)), Some(es), "{code}");
            }
            assert_eq!(shown.len(), theirs.len() + ES.len(), "{code}: every other text is upstream's");
        }
        assert_eq!(super::texts("de").count(), 0);
    }
}
