//! Lista de jogos e busca.

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GameType {
    Game,
    Demo,
    Mod,
    Other,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Game {
    pub id: u32,
    pub name: String,
    pub kind: GameType,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ListError;

pub fn parse_list(xml: &str) -> Result<Vec<(u32, GameType)>, ListError> {
    let document = roxmltree::Document::parse(xml).map_err(|_| ListError)?;
    let root = document.root_element();
    if !root.has_tag_name("games") {
        return Err(ListError);
    }
    Ok(root
        .children()
        .filter(|n| n.has_tag_name("game"))
        .filter_map(|n| {
            let kind = match n.attribute("type").unwrap_or("normal") {
                "" | "normal" => GameType::Game,
                "demo" => GameType::Demo,
                "mod" => GameType::Mod,
                _ => GameType::Other,
            };
            Some((n.text()?.trim().parse().ok()?, kind))
        })
        .collect())
}

/// Texto para comparar sem diferenciar maiúsculas nem acentos.
pub fn fold(text: &str) -> String {
    let plain = |c| match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ç' => 'c',
        'ñ' => 'n',
        other => other,
    };
    text.to_lowercase().chars().map(plain).collect()
}

pub fn search<'a>(games: &'a [Game], query: &str, kind: Option<GameType>) -> Vec<&'a Game> {
    let query = fold(query.trim());
    games
        .iter()
        .filter(|g| kind.is_none_or(|k| k == g.kind))
        .filter(|g| fold(&g.name).contains(&query) || g.id.to_string().contains(&query))
        .collect()
}

/// ID digitado que não está na lista e por isso pode ser aberto direto.
pub fn unlisted_id(games: &[Game], query: &str) -> Option<u32> {
    let id = query.trim().parse().ok().filter(|id| *id != 0)?;
    games.iter().all(|g| g.id != id).then_some(id)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn games() -> Vec<Game> {
        [(702110, "Mina 47", GameType::Game), (410219, "Farol: Demo", GameType::Demo)]
            .map(|(id, name, kind)| Game { id, name: name.into(), kind })
            .into()
    }

    #[test]
    fn reads_types() {
        let xml = r#"<games><game>1</game><game type="demo">2</game><game type="junk">3</game><game>x</game></games>"#;
        assert_eq!(
            parse_list(xml),
            Ok(vec![(1, GameType::Game), (2, GameType::Demo), (3, GameType::Other)])
        );
        assert_eq!(parse_list("<html></html>"), Err(ListError));
        assert_eq!(parse_list("nada"), Err(ListError));
    }

    #[test]
    fn search_by_name_or_id() {
        let games = games();
        assert_eq!(search(&games, "702110", None)[0].name, "Mina 47");
        assert_eq!(search(&games, " FAROL", None)[0].id, 410219);
        assert_eq!(search(&games, "", Some(GameType::Demo)).len(), 1);
    }

    #[test]
    fn fold_ignores_case_and_accents() {
        assert_eq!(fold("ÓRBITA Ação"), "orbita acao");
        assert!(fold("Órbita") < fold("Reino"));
    }

    #[test]
    fn unlisted_id_only_for_missing_number() {
        let games = games();
        assert_eq!(unlisted_id(&games, "480"), Some(480));
        assert_eq!(unlisted_id(&games, "702110"), None);
        assert_eq!(unlisted_id(&games, "mina"), None);
        assert_eq!(unlisted_id(&games, "0"), None);
    }
}
