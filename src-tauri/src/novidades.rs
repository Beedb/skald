//! Verificação de nova versão (opcional, desligada por padrão): consulta a
//! última versão geral no desktop e as releases com APK no Android. Só roda com a configuração `verificar_versao` ligada.

use serde::{Deserialize, Serialize};

const URL: &str = "https://api.github.com/repos/Beedb/skald/releases/latest";

#[derive(Serialize, Debug, PartialEq)]
pub struct NovaVersao {
    /// Sem o "v" (ex.: "0.3.0").
    pub versao: String,
    /// Página da release no GitHub.
    pub url: String,
}

#[derive(Deserialize)]
struct Release {
    tag_name: String,
    html_url: String,
}

/// "v0.10.2" → [0, 10, 2]; sufixos como "-beta" são ignorados.
fn partes(v: &str) -> Option<Vec<u64>> {
    let v = v.trim().trim_start_matches(['v', 'V']);
    let v = v.split(['-', '+']).next()?;
    v.split('.').map(|p| p.parse().ok()).collect()
}

/// `nova` é maior que `atual`? Versões ilegíveis contam como "não".
pub fn maior(nova: &str, atual: &str) -> bool {
    match (partes(nova), partes(atual)) {
        (Some(mut a), Some(mut b)) => {
            let n = a.len().max(b.len());
            a.resize(n, 0);
            b.resize(n, 0);
            a > b
        }
        _ => false,
    }
}

#[derive(Deserialize)]
struct ReleaseAndroid {
    #[serde(flatten)]
    release: Release,
    draft: bool,
    prerelease: bool,
    assets: Vec<Arquivo>,
}

#[derive(Deserialize)]
struct Arquivo {
    name: String,
    state: String,
}

fn consultar(url: &str) -> Result<String, String> {
    crate::enriquecer::agente()
        .get(url)
        .header("Accept", "application/vnd.github+json")
        .call()
        .map_err(|e| crate::enriquecer::erro_rede(e, "GitHub"))?
        .body_mut()
        .read_to_string()
        .map_err(|e| e.to_string())
}

fn aviso(release: Release, atual: &str) -> Option<NovaVersao> {
    if !maior(&release.tag_name, atual)
        || !release
            .html_url
            .starts_with("https://github.com/Beedb/skald/releases/tag/")
    {
        return None;
    }
    Some(NovaVersao {
        versao: release.tag_name.trim_start_matches(['v', 'V']).to_string(),
        url: release.html_url,
    })
}

fn mais_recente_android(releases: Vec<ReleaseAndroid>, atual: &str) -> Option<NovaVersao> {
    let mut nova: Option<NovaVersao> = None;
    for item in releases {
        let versao = item.release.tag_name.trim_start_matches('v');
        let apk = format!("skald-{versao}-android-arm64.apk");
        if item.draft
            || item.prerelease
            || !versao.split('.').all(|p| p.parse::<u64>().is_ok())
            || !item
                .assets
                .iter()
                .any(|a| a.state == "uploaded" && a.name == apk)
        {
            continue;
        }
        if let Some(v) = aviso(item.release, nova.as_ref().map_or(atual, |v| &v.versao)) {
            nova = Some(v);
        }
    }
    nova
}

pub fn verificar(instalada: &str) -> Result<Option<NovaVersao>, String> {
    let mut atual = instalada.to_owned();
    if cfg!(target_os = "android") {
        // A revisão da tag vX.Y.Z.W é o metadado numérico da versão Tauri X.Y.Z+W.
        atual = atual.replace('+', ".");
    }
    if cfg!(debug_assertions) {
        atual = std::env::var("SKALD_VERSAO_FINGIDA").unwrap_or(atual);
    }
    if cfg!(target_os = "android") {
        let mut nova: Option<NovaVersao> = None;
        for pagina in 1.. {
            let url = format!(
                "https://api.github.com/repos/Beedb/skald/releases?per_page=50&page={pagina}"
            );
            let lista: Vec<ReleaseAndroid> =
                serde_json::from_str(&consultar(&url)?).map_err(|e| e.to_string())?;
            let ultima = lista.len() < 50;
            if let Some(v) =
                mais_recente_android(lista, nova.as_ref().map_or(&atual, |v| &v.versao))
            {
                nova = Some(v);
            }
            if ultima {
                break;
            }
        }
        return Ok(nova);
    }
    let release = serde_json::from_str(&consultar(URL)?).map_err(|e| e.to_string())?;
    Ok(aviso(release, &atual))
}

#[cfg(test)]
mod testes {
    use super::maior;

    #[test]
    fn compara_versoes() {
        assert!(maior("v0.3.0", "0.2.0"));
        assert!(maior("0.10.0", "0.9.9"));
        assert!(maior("1.0", "0.99.1"));
        assert!(maior("v0.2.1", "0.2"));
        assert!(!maior("v0.2.0", "0.2.0"));
        assert!(!maior("0.2", "0.2.0"));
        assert!(!maior("v0.1.9", "0.2.0"));
        assert!(!maior("v0.3.0-beta", "0.3.0"));
        assert!(!maior("lixo", "0.2.0"));
    }

    #[test]
    fn aviso_android_exige_apk_publicado_e_revisao_superior() {
        let item = |versao: &str, arquivo: &str, rascunho, previa| super::ReleaseAndroid {
            release: super::Release {
                tag_name: format!("v{versao}"),
                html_url: format!("https://github.com/Beedb/skald/releases/tag/v{versao}"),
            },
            draft: rascunho,
            prerelease: previa,
            assets: vec![super::Arquivo {
                name: arquivo.into(),
                state: "uploaded".into(),
            }],
        };
        let releases = || {
            vec![
                item("0.6.0", "skald.deb", false, false),
                item("0.7.0", "skald-0.7.0-android-arm64.apk", true, false),
                item("0.8.0", "skald-0.8.0-android-arm64.apk", false, true),
                item("0.5.1.3", "skald-0.5.1.3-android-arm64.apk", false, false),
                item("0.5.1", "skald-0.5.1-android-arm64.apk", false, false),
            ]
        };
        assert_eq!(
            super::mais_recente_android(releases(), "0.5.1.2")
                .unwrap()
                .versao,
            "0.5.1.3"
        );
        assert!(super::mais_recente_android(releases(), "0.5.1.3").is_none());
        assert!(super::mais_recente_android(releases(), "0.6.0").is_none());
    }

    /// Consulta de verdade: `cargo test ensaio_novidades -- --ignored --nocapture`.
    #[test]
    #[ignore]
    fn ensaio_novidades() {
        println!("{:?}", super::verificar(env!("CARGO_PKG_VERSION")));
    }
}
