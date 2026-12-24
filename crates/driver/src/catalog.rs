//! A busca de drivers do site da NVIDIA. O serviço não é documentado: nada do que ele diz é tido como certo.

use serde_json::Value;

use crate::{
    address::Address,
    http::Net,
    machine::{Computer, without_brand},
    notes::{percent_decode, plain_text, unescape},
    problem::Problem,
    state::{Offer, Release},
    version::Version,
};

/// Página geral, para quando não há uma da versão.
pub(crate) const PAGE: &str = "https://www.nvidia.com/pt-br/drivers/";

const LOOKUP: &str = "https://www.nvidia.com/Download/API/lookupValueSearch.aspx?TypeID=";
const SERIES: u32 = 2;
const CARDS: u32 = 3;
const SEARCH: &str =
    "https://gfwsl.geforce.com/services_toolkit/services/com/nvidia/services/AjaxDriverService.php?func=DriverManualLookup";
const WINDOWS_11: u32 = 135;
const WINDOWS_10: u32 = 57;
const NOT_FOUND: &str = "DriverDownloadIDNotFound";

pub(crate) struct Catalog<'a> {
    net: &'a dyn Net,
}

impl<'a> Catalog<'a> {
    pub fn new(net: &'a dyn Net) -> Self {
        Self { net }
    }

    pub fn latest(&self, computer: &Computer) -> Result<Offer, Problem> {
        let card = self.find(computer)?;
        let system = if computer.windows_11 { WINDOWS_11 } else { WINDOWS_10 };
        let answer = self.net.text(&format!(
            "{SEARCH}&psfid={}&pfid={}&osID={system}&languageCode=1046&beta=0&isWHQL=1&dltype=-1&dch=1&upCRD=0&sort1=0&numberOfResults=1",
            card.parent, card.value
        ))?;
        Self::read(&answer, computer)
    }

    /// O nome tem de ser igual: "RTX 5070" e "RTX 5070 Ti" são placas diferentes.
    fn find(&self, computer: &Computer) -> Result<Entry, Problem> {
        let same = |name: &str| without_brand(name).eq_ignore_ascii_case(without_brand(&computer.card));
        let mut found: Vec<Entry> = self.lookup(CARDS)?.into_iter().filter(|entry| same(&entry.name)).collect();
        // Até a série 20, a placa de mesa e a de notebook têm o mesmo nome e pacotes diferentes: só a série diz qual é qual.
        if found.len() > 1 {
            let notebooks: Vec<u32> =
                self.lookup(SERIES)?.into_iter().filter(|series| series.name.contains("(Notebook")).map(|series| series.value).collect();
            found.retain(|entry| notebooks.contains(&entry.parent) == computer.notebook);
        }
        match (found.pop(), found.is_empty()) {
            (Some(entry), true) => Ok(entry),
            _ => Err(Problem::UnknownCard(computer.card.clone())),
        }
    }

    fn lookup(&self, kind: u32) -> Result<Vec<Entry>, Problem> {
        let entries = Entry::read_all(&self.net.text(&format!("{LOOKUP}{kind}"))?);
        if entries.is_empty() { Err(Problem::Answer(format!("lista {kind} vazia"))) } else { Ok(entries) }
    }

    fn read(answer: &str, computer: &Computer) -> Result<Offer, Problem> {
        let strange = |what: &str| Problem::Answer(format!("busca de driver: {what}"));
        let answer: Value = serde_json::from_str(answer).map_err(|error| strange(&error.to_string()))?;
        let info = &answer["IDS"][0]["downloadInfo"];
        if info["Messaging"][0]["MessageCode"] == NOT_FOUND {
            return Err(Problem::NoDriver(computer.card.clone()));
        }
        let text = |name: &str| info[name].as_str().map(str::trim).filter(|text| !text.is_empty());

        let version = text("Version").and_then(Version::parse).ok_or_else(|| strange("sem versão"))?;
        let url = text("DownloadURL").ok_or_else(|| strange("sem endereço"))?;
        let address = Address::parse(url)?;
        if !address.path.to_ascii_lowercase().ends_with(".exe") {
            return Err(strange("o endereço não é de um instalador"));
        }
        let page = text("DetailsURL").filter(|page| Address::parse(page).is_ok()).unwrap_or(PAGE);
        let release = Release {
            version: version.to_string(),
            date: text("ReleaseDateTime").map(|date| readable_date(&percent_decode(date))).unwrap_or_default(),
            bytes: text("DownloadURLFileSize").and_then(|size| read_size(&percent_decode(size))),
            notes: text("ReleaseNotes").map(|notes| plain_text(&percent_decode(notes))).unwrap_or_default(),
            page: page.into(),
        };
        Ok(Offer { version, url: url.into(), release })
    }
}

/// Uma linha das listas do site: a placa e a série dela, ou a série e o tipo de produto.
#[derive(Debug, PartialEq)]
struct Entry {
    parent: u32,
    name: String,
    value: u32,
}

impl Entry {
    /// `<LookupValue ParentID="131"><Name>…</Name><Value>1068</Value></LookupValue>`. Pula a linha que não entender.
    fn read_all(xml: &str) -> Vec<Self> {
        xml.split("<LookupValue ").skip(1).filter_map(Self::read).collect()
    }

    fn read(xml: &str) -> Option<Self> {
        let between = |start: &str, end: &str| Some(xml.split_once(start)?.1.split_once(end)?.0.trim());
        Some(Self {
            parent: between("ParentID=\"", "\"")?.parse().ok()?,
            name: unescape(between("<Name>", "</Name>")?),
            value: between("<Value>", "</Value>")?.parse().ok()?,
        })
    }
}

/// `2026 dezembro 1` vira `1 de dezembro de 2026`. Em outro formato, fica como veio.
fn readable_date(date: &str) -> String {
    let parts: Vec<&str> = date.split_whitespace().collect();
    match parts[..] {
        [year, month, day] if year.parse::<u16>().is_ok() && day.parse::<u8>().is_ok() => {
            format!("{day} de {} de {year}", month.to_lowercase())
        }
        _ => date.into(),
    }
}

/// `1.04 GB` em bytes. O site conta de mil em mil.
fn read_size(size: &str) -> Option<u64> {
    let (number, unit) = size.trim().split_once(' ')?;
    let unit = match unit.trim().to_ascii_uppercase().as_str() {
        "KB" => 1e3,
        "MB" => 1e6,
        "GB" => 1e9,
        _ => return None,
    };
    let number: f64 = number.replace(',', ".").parse().ok()?;
    (number.is_finite() && number > 0.0).then_some((number * unit).round() as u64)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fake::{self, FakeNet};

    fn find(card: &str, notebook: bool) -> Result<Entry, Problem> {
        let net = FakeNet::default();
        Catalog::new(&net).find(&Computer { card: card.into(), notebook, ..fake::computer("600.00") })
    }

    fn read(answer: &str) -> Result<Offer, Problem> {
        Catalog::read(answer, &fake::computer("600.00"))
    }

    #[test]
    fn the_card_is_found_by_its_whole_name() {
        assert_eq!(find("GeForce RTX 5070 Ti", false).unwrap().value, 1068);
        assert_eq!(find("NVIDIA geforce rtx 5070", false).unwrap().value, 1070);
        assert_eq!(find("GeForce RTX 5070 Laptop GPU", true).unwrap().value, 1077);
        for card in ["RTX 5070", "GeForce RTX 507", "GeForce RTX 9999", ""] {
            assert!(matches!(find(card, false), Err(Problem::UnknownCard(_))), "{card}");
        }
    }

    #[test]
    fn the_same_name_on_a_notebook_is_another_card() {
        assert_eq!(find("GeForce RTX 2060", false).unwrap().value, 887);
        assert_eq!(find("GeForce RTX 2060", true).unwrap().value, 888);
    }

    #[test]
    fn the_answer_becomes_a_release() {
        let offer = read(&fake::answer("621.47")).unwrap();
        assert_eq!(offer.version, Version::parse("621.47").unwrap());
        assert_eq!(offer.url, fake::URL);
        assert_eq!(
            offer.release,
            Release {
                version: "621.47".into(),
                date: "1 de dezembro de 2026".into(),
                bytes: Some(1_040_000_000),
                notes: "Game Ready\n• Um & dois".into(),
                page: "https://www.nvidia.com/pt-br/drivers/details/289065/".into(),
            }
        );
    }

    #[test]
    fn what_only_decorates_may_be_missing() {
        let offer = read(r#"{"IDS":[{"downloadInfo":{"Version":"621.47","DownloadURL":"https://a.nvidia.com/b.exe","DetailsURL":"https://example.org/"}}]}"#).unwrap();
        assert_eq!(
            offer.release,
            Release { version: "621.47".into(), date: String::new(), bytes: None, notes: String::new(), page: PAGE.into() }
        );
        assert_eq!(readable_date("Tue Dec 01, 2026"), "Tue Dec 01, 2026");
        assert_eq!(read_size("956,7 MB"), Some(956_700_000));
        assert_eq!(read_size("muito"), None);
    }

    #[test]
    fn a_strange_answer_is_never_an_offer() {
        for answer in [
            "",
            "<html>manutenção</html>",
            "[]",
            "null",
            r#"{"Success":"1","IDS":[]}"#,
            r#"{"IDS":[{"downloadInfo":{"Version":621.47,"DownloadURL":"https://a.nvidia.com/b.exe"}}]}"#,
            r#"{"IDS":[{"downloadInfo":{"Version":"../x","DownloadURL":"https://a.nvidia.com/b.exe"}}]}"#,
            r#"{"IDS":[{"downloadInfo":{"Version":"621.47"}}]}"#,
            r#"{"IDS":[{"downloadInfo":{"Version":"621.47","DownloadURL":"http://a.nvidia.com/b.exe"}}]}"#,
            r#"{"IDS":[{"downloadInfo":{"Version":"621.47","DownloadURL":"https://example.org/b.exe"}}]}"#,
            r#"{"IDS":[{"downloadInfo":{"Version":"621.47","DownloadURL":"https://a.nvidia.com/b.zip"}}]}"#,
        ] {
            assert!(matches!(read(answer), Err(Problem::Answer(_))), "{answer}");
        }
        let none =
            r#"{"Success":"0","IDS":[{"downloadInfo":{"Success":"0","ID":"","Messaging":[{"MessageCode":"DriverDownloadIDNotFound"}]}}]}"#;
        assert!(matches!(read(none), Err(Problem::NoDriver(_))));
    }

    #[test]
    #[ignore = "usa a internet"]
    fn the_real_site_answers_for_known_cards() {
        use crate::http::Http;
        for (card, notebook, windows_11, package) in [
            ("GeForce RTX 5070 Ti", false, true, "desktop"),
            ("GeForce RTX 5070 Ti", false, false, "desktop"),
            ("GeForce RTX 2060", false, true, "desktop"),
            ("GeForce RTX 2060", true, true, "notebook"),
        ] {
            let computer = Computer { card: card.into(), notebook, windows_11, ..fake::computer("1.00") };
            let offer = Catalog::new(&Http).latest(&computer).unwrap();
            println!("{offer:#?}");
            assert!(offer.version > computer.driver && offer.url.contains(package), "{}", offer.url);
            assert!(offer.release.bytes.unwrap() > 300_000_000 && !offer.release.date.is_empty());
            assert!(!offer.release.notes.is_empty() && !offer.release.notes.contains(['<', '>']));
        }
        let unknown = Computer { card: "GeForce RTX 9999".into(), ..fake::computer("1.00") };
        assert!(matches!(Catalog::new(&Http).latest(&unknown), Err(Problem::UnknownCard(_))));
    }
}
