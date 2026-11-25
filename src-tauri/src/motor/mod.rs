//! Motor do Skáld: banco, player, fila, histórico… sem depender do Tauri, para o Android
//! Auto e o widget tocarem com o app fechado (plano em `docs/motor-android.md`).
//!
//! Regra: nada aqui (nem em `caminhos.rs`) usa o Tauri; o teste `independe_da_interface` confere.
//! Por enquanto o motor só abre o banco nas pastas do app; o resto vem nas próximas etapas.

use rusqlite::Connection;

pub use crate::caminhos::Pastas;

/// Define as pastas do processo (a primeira definição vale), cria a de dados, abre o banco
/// (com as migrações) e aponta capas e letras guardadas no Skáld.
pub fn abrir_banco(pastas: Pastas) -> Result<Connection, String> {
    crate::caminhos::definir(pastas);
    let dir = crate::caminhos::dados()?;
    std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
    let conn = crate::db::open(&dir.join("skald.db")).map_err(|e| e.to_string())?;
    crate::details::definir_pasta_capas(dir.join("capas"));
    crate::letras::definir_pasta(dir.join("letras"));
    Ok(conn)
}

#[cfg(test)]
mod testes {
    use std::path::Path;

    /// O motor e as pastas não podem depender do Tauri (senão não sobem sem a tela no Android).
    #[test]
    fn independe_da_interface() {
        let src = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut arquivos = vec![src.join("caminhos.rs")];
        for e in std::fs::read_dir(src.join("motor")).unwrap() {
            arquivos.push(e.unwrap().path());
        }
        for a in arquivos {
            let texto = std::fs::read_to_string(&a).unwrap();
            for (n, linha) in texto.lines().enumerate() {
                let codigo = linha.split("//").next().unwrap_or("");
                // Montado aos pedaços para esta própria linha não contar.
                let proibido = ["tau", "ri"].concat();
                assert!(!codigo.contains(&proibido), "{}:{}: {linha}", a.display(), n + 1);
            }
        }
    }

    /// Sobe o banco nas pastas do processo sem Tauri e cria o player.
    #[test]
    fn sobe_sozinho() {
        let raiz = crate::teste_util::pasta("skald-motor");
        let pastas = super::Pastas {
            dados: raiz.join("dados"),
            cache: raiz.join("cache"),
            musica: Some(raiz.join("Música")),
        };
        let conn = super::abrir_banco(pastas).unwrap();
        let versao: i64 = conn.pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(versao, crate::db::versao_atual());
        // Outro teste pode ter definido as pastas antes (o processo é um só): vale a primeira.
        assert!(crate::caminhos::dados().unwrap().join("skald.db").is_file());
        if crate::player::gst_iniciar().is_ok() {
            crate::player::Player::new(|_| {}, || None).unwrap();
        }
    }
}
