//! `.app` の中から、Finder に出る名前（ローカライズされた表示名）を読む。
//!
//! 表示名は次の順に探す。どれも無ければ `None` を返し、呼び出し側はファイル名を使う。
//!
//! 1. 利用者の言語の順に、その言語の表示名の表を探す。見つかった最初の表だけを使う
//!    - `Contents/Resources/InfoPlist.loctable` — 全部の言語を 1 つにまとめた plist（macOS 付属のアプリ）
//!    - `Contents/Resources/<言語>.lproj/InfoPlist.strings` — 言語ごとの表（ほかの多くのアプリ）
//! 2. 表の `CFBundleDisplayName`、無ければ `CFBundleName` を使う
//! 3. その値が `Contents/Info.plist` の `CFBundleDisplayName`・`CFBundleName` のどちらかと同じなら、言語で名前を変えていないので使わない。
//!    `Info.plist` の名前は「Code」のような短い社内向けの名前のことがあり、Finder もそれを出さずにファイル名を出す

use std::path::Path;

use plist::{Dictionary, Value};

const NAME_KEYS: [&str; 2] = ["CFBundleDisplayName", "CFBundleName"];

/// `app`（`.app` のフォルダ）の表示名。`languages` は利用者が選んだ言語を優先する順に並べたもの（例: `ja-JP`, `en`）
pub fn display_name(app: &Path, languages: &[String]) -> Option<String> {
    let resources = app.join("Contents/Resources");
    let loctable = read_dict(&resources.join("InfoPlist.loctable"));
    let table = languages
        .iter()
        .flat_map(|lang| lproj_candidates(lang))
        .find_map(|lang| {
            let from_loctable = loctable
                .as_ref()
                .and_then(|t| t.get(&lang))
                .and_then(Value::as_dictionary)
                .cloned();
            from_loctable
                .or_else(|| read_dict(&resources.join(format!("{lang}.lproj/InfoPlist.strings"))))
        })?;
    let info = read_dict(&app.join("Contents/Info.plist")).unwrap_or_default();

    let name = NAME_KEYS.iter().find_map(|key| {
        let name = table.get(key)?.as_string()?.trim();
        (!name.is_empty()).then_some(name)
    })?;
    let unlocalized = NAME_KEYS
        .iter()
        .filter_map(|key| info.get(key)?.as_string())
        .any(|n| n.trim() == name);
    (!unlocalized).then(|| name.to_string())
}

/// 言語の名前から、`.lproj` や表の鍵として探す名前を、合いやすい順に並べる。
/// `zh-Hans-CN` なら `zh-Hans-CN`, `zh_Hans_CN`, `zh-Hans`, `zh_Hans`, `zh`。古いアプリの `Japanese.lproj` のような名前も足す
fn lproj_candidates(lang: &str) -> Vec<String> {
    let parts: Vec<&str> = lang.split(['-', '_']).filter(|p| !p.is_empty()).collect();
    let mut names: Vec<String> = Vec::new();
    for n in (1..=parts.len()).rev() {
        for sep in ["-", "_"] {
            let name = parts[..n].join(sep);
            if !names.contains(&name) {
                names.push(name);
            }
        }
    }
    let legacy = match parts.first().copied() {
        Some("ja") => Some("Japanese"),
        Some("en") => Some("English"),
        Some("fr") => Some("French"),
        Some("de") => Some("German"),
        Some("es") => Some("Spanish"),
        Some("it") => Some("Italian"),
        Some("nl") => Some("Dutch"),
        _ => None,
    };
    names.extend(legacy.map(String::from));
    names
}

/// plist（XML・バイナリ・`.strings` の `"鍵" = "値";` の形）を辞書として読む。読めなければ `None`
fn read_dict(path: &Path) -> Option<Dictionary> {
    let bytes = std::fs::read(path).ok()?;
    if let Ok(Value::Dictionary(dict)) = plist::from_bytes::<Value>(&bytes) {
        return Some(dict);
    }
    // `.strings` は外側の `{ }` を省いた形で、UTF-16 で書かれていることも多い。文字列に直し、`{ }` で包んで読み直す
    let text = match decode_utf16(&bytes) {
        Some(text) => text,
        None => String::from_utf8(bytes).ok()?,
    };
    let text = text.trim_start_matches('\u{feff}');
    match plist::from_reader_ascii::<_, Value>(format!("{{{text}\n}}").as_bytes()).ok()? {
        Value::Dictionary(dict) => Some(dict),
        _ => None,
    }
}

/// 先頭の BOM で UTF-16 と分かるものを文字列に直す。BOM が無ければ `None`
fn decode_utf16(bytes: &[u8]) -> Option<String> {
    let (body, little) = match bytes {
        [0xff, 0xfe, rest @ ..] => (rest, true),
        [0xfe, 0xff, rest @ ..] => (rest, false),
        _ => return None,
    };
    let units: Vec<u16> = body
        .as_chunks::<2>()
        .0
        .iter()
        .map(|c| {
            if little {
                u16::from_le_bytes([c[0], c[1]])
            } else {
                u16::from_be_bytes([c[0], c[1]])
            }
        })
        .collect();
    String::from_utf16(&units).ok()
}

/// 利用者が選んだ言語を、優先する順に返す。
/// `~/Library/Preferences/.GlobalPreferences.plist` の `AppleLanguages`（システム設定の「優先する言語」）を読み、
/// 読めなければ `LANG`（例: `ja_JP.UTF-8`）、それも無ければ英語にする
pub fn preferred_languages(home: Option<&Path>, lang_env: Option<&str>) -> Vec<String> {
    let from_prefs = home
        .and_then(|h| read_dict(&h.join("Library/Preferences/.GlobalPreferences.plist")))
        .and_then(|d| d.get("AppleLanguages").and_then(Value::as_array).cloned())
        .map(|langs| {
            langs
                .iter()
                .filter_map(Value::as_string)
                .map(String::from)
                .collect::<Vec<_>>()
        })
        .filter(|langs| !langs.is_empty());
    if let Some(langs) = from_prefs {
        return langs;
    }
    let from_env = lang_env
        .and_then(|l| l.split('.').next())
        .filter(|l| !l.is_empty() && *l != "C" && *l != "POSIX");
    vec![from_env.unwrap_or("en").to_string()]
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    /// 偽の `.app` を作る。`files` は `.app` の中の相対パスと中身
    fn fake_app(dir: &Path, name: &str, files: &[(&str, Vec<u8>)]) -> PathBuf {
        let app = dir.join(format!("{name}.app"));
        for (rel, body) in files {
            let path = app.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, body).unwrap();
        }
        app
    }

    fn xml(dict: &[(&str, &str)]) -> Vec<u8> {
        let mut d = Dictionary::new();
        for (k, v) in dict {
            d.insert(k.to_string(), Value::String(v.to_string()));
        }
        let mut out = Vec::new();
        plist::to_writer_xml(&mut out, &Value::Dictionary(d)).unwrap();
        out
    }

    /// `.strings` の形（`"鍵" = "値";`）を、BOM 付きの UTF-16 LE で書く。古いアプリによくある形
    fn strings_utf16(dict: &[(&str, &str)]) -> Vec<u8> {
        let text: String = dict
            .iter()
            .map(|(k, v)| format!("/* 説明 */\n\"{k}\" = \"{v}\";\n"))
            .collect();
        let mut out = vec![0xff, 0xfe];
        for unit in text.encode_utf16() {
            out.extend(unit.to_le_bytes());
        }
        out
    }

    /// 言語ごとの表を 1 つにまとめたバイナリの plist（`InfoPlist.loctable`）
    fn loctable(tables: &[(&str, &[(&str, &str)])]) -> Vec<u8> {
        let mut root = Dictionary::new();
        for (lang, dict) in tables {
            let mut d = Dictionary::new();
            for (k, v) in *dict {
                d.insert(k.to_string(), Value::String(v.to_string()));
            }
            root.insert(lang.to_string(), Value::Dictionary(d));
        }
        let mut out = Vec::new();
        plist::to_writer_binary(&mut out, &Value::Dictionary(root)).unwrap();
        out
    }

    fn langs(l: &[&str]) -> Vec<String> {
        l.iter().map(|s| s.to_string()).collect()
    }

    #[test]
    fn reads_the_name_for_the_users_language_from_a_loctable() {
        let tmp = tempfile::tempdir().unwrap();
        let app = fake_app(
            tmp.path(),
            "Calculator",
            &[
                (
                    "Contents/Info.plist",
                    xml(&[("CFBundleName", "Calculator")]),
                ),
                (
                    "Contents/Resources/InfoPlist.loctable",
                    loctable(&[
                        ("en", &[("CFBundleDisplayName", "Calculator")]),
                        ("ja", &[("CFBundleDisplayName", "計算機")]),
                    ]),
                ),
            ],
        );
        assert_eq!(
            display_name(&app, &langs(&["ja-JP", "en"])).as_deref(),
            Some("計算機")
        );
        // 英語の利用者には、ファイル名と同じ名前しか無いので、表示名は無い（ファイル名を使う）
        assert_eq!(display_name(&app, &langs(&["en-US"])), None);
    }

    #[test]
    fn reads_utf16_strings_in_an_lproj_folder_and_prefers_the_display_name() {
        let tmp = tempfile::tempdir().unwrap();
        let app = fake_app(
            tmp.path(),
            "Calendar",
            &[(
                "Contents/Resources/ja.lproj/InfoPlist.strings",
                strings_utf16(&[
                    ("CFBundleName", "暦"),
                    ("CFBundleDisplayName", "カレンダー"),
                ]),
            )],
        );
        assert_eq!(
            display_name(&app, &langs(&["ja"])).as_deref(),
            Some("カレンダー")
        );
    }

    #[test]
    fn falls_back_to_the_bundle_name_and_reads_old_lproj_names() {
        let tmp = tempfile::tempdir().unwrap();
        let app = fake_app(
            tmp.path(),
            "Notes",
            &[(
                "Contents/Resources/Japanese.lproj/InfoPlist.strings",
                xml(&[("CFBundleName", "メモ")]),
            )],
        );
        assert_eq!(
            display_name(&app, &langs(&["ja-JP"])).as_deref(),
            Some("メモ")
        );
    }

    #[test]
    fn uses_the_first_language_that_the_app_has() {
        let tmp = tempfile::tempdir().unwrap();
        let app = fake_app(
            tmp.path(),
            "Maps",
            &[
                (
                    "Contents/Resources/fr.lproj/InfoPlist.strings",
                    xml(&[("CFBundleDisplayName", "Plans")]),
                ),
                (
                    "Contents/Resources/ja.lproj/InfoPlist.strings",
                    xml(&[("CFBundleDisplayName", "マップ")]),
                ),
            ],
        );
        // 1 番目の言語（ドイツ語）の表が無いので、2 番目のフランス語を使う
        assert_eq!(
            display_name(&app, &langs(&["de", "fr", "ja"])).as_deref(),
            Some("Plans")
        );
    }

    #[test]
    fn ignores_a_localized_name_that_is_the_same_as_the_unlocalized_one() {
        // 例: ファイル名は「Code Studio」だが、Info.plist の名前は短い「Code」。日本語の表も同じ「Code」
        let tmp = tempfile::tempdir().unwrap();
        let app = fake_app(
            tmp.path(),
            "Code Studio",
            &[
                ("Contents/Info.plist", xml(&[("CFBundleName", "Code")])),
                (
                    "Contents/Resources/ja.lproj/InfoPlist.strings",
                    xml(&[("CFBundleName", "Code")]),
                ),
            ],
        );
        assert_eq!(display_name(&app, &langs(&["ja"])), None);
    }

    #[test]
    fn returns_none_when_nothing_can_be_read() {
        let tmp = tempfile::tempdir().unwrap();
        // 中身の無い .app、壊れた表、空の名前
        let empty = fake_app(tmp.path(), "Empty", &[]);
        let broken = fake_app(
            tmp.path(),
            "Broken",
            &[(
                "Contents/Resources/ja.lproj/InfoPlist.strings",
                b"not a plist {".to_vec(),
            )],
        );
        let blank = fake_app(
            tmp.path(),
            "Blank",
            &[(
                "Contents/Resources/ja.lproj/InfoPlist.strings",
                xml(&[("CFBundleDisplayName", "  ")]),
            )],
        );
        for app in [empty, broken, blank] {
            assert_eq!(display_name(&app, &langs(&["ja"])), None, "{app:?}");
        }
    }

    #[test]
    fn lproj_candidates_go_from_specific_to_general() {
        assert_eq!(
            lproj_candidates("zh-Hans-CN"),
            ["zh-Hans-CN", "zh_Hans_CN", "zh-Hans", "zh_Hans", "zh"]
        );
        assert_eq!(lproj_candidates("ja"), ["ja", "Japanese"]);
    }

    #[test]
    fn preferred_languages_come_from_the_global_preferences_then_lang() {
        let tmp = tempfile::tempdir().unwrap();
        let prefs = tmp.path().join("Library/Preferences");
        std::fs::create_dir_all(&prefs).unwrap();
        let mut d = Dictionary::new();
        d.insert(
            "AppleLanguages".into(),
            Value::Array(vec!["ja-JP".into(), "en-JP".into()]),
        );
        plist::to_file_binary(
            prefs.join(".GlobalPreferences.plist"),
            &Value::Dictionary(d),
        )
        .unwrap();

        assert_eq!(
            preferred_languages(Some(tmp.path()), Some("fr_FR.UTF-8")),
            ["ja-JP", "en-JP"]
        );
        let elsewhere = tmp.path().join("missing");
        assert_eq!(
            preferred_languages(Some(&elsewhere), Some("fr_FR.UTF-8")),
            ["fr_FR"]
        );
        assert_eq!(preferred_languages(None, Some("C")), ["en"]);
        assert_eq!(preferred_languages(None, None), ["en"]);
    }
}
