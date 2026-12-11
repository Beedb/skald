//! Pastas de dados, de cache e de música do app, definidas uma vez por processo.
//!
//! Não depende do Tauri (faz parte do motor, ver `docs/motor-android.md`). No desktop o
//! `setup` do Tauri as calcula com `app.path()` e chama `definir`. No Android o plugin de
//! caminhos do Tauri só responde com a atividade aberta, e o motor pode subir sem ela
//! (Android Auto): o Kotlin informa as pastas (`Context.dataDir` e `cacheDir`, as mesmas do
//! Tauri, e a Música pública) por `Midia.iniciarNativo` antes de o Rust iniciar.

use std::path::PathBuf;
use std::sync::OnceLock;

#[derive(Clone, Debug)]
pub struct Pastas {
    /// Banco, capas e letras guardadas no Skáld.
    pub dados: PathBuf,
    /// Miniaturas e capas enviadas ao sistema.
    pub cache: PathBuf,
    /// Música da pessoa (destino das baixadas do Drive e dos podcasts). No Android é a
    /// pública (`/storage/emulated/0/Music`): a do Tauri é privada do app e some ao
    /// desinstalar. `None`: o sistema não tem uma.
    pub musica: Option<PathBuf>,
}

static PASTAS: OnceLock<Pastas> = OnceLock::new();

/// Só a primeira chamada vale (no Android o Kotlin chega antes do Tauri).
pub fn definir(p: Pastas) {
    let _ = PASTAS.set(p);
}

/// As pastas já definidas (no Android, pelo Kotlin), para ligar o motor sem a tela.
#[cfg_attr(not(target_os = "android"), allow(dead_code))]
pub fn definidas() -> Option<Pastas> {
    PASTAS.get().cloned()
}

fn pastas() -> Result<&'static Pastas, String> {
    PASTAS.get().ok_or_else(|| "As pastas do app ainda não foram definidas.".to_string())
}

/// Pasta de dados do app (banco, capas e letras guardadas no Skáld).
pub fn dados() -> Result<PathBuf, String> {
    Ok(pastas()?.dados.clone())
}

/// Pasta de cache do app (miniaturas, capas enviadas ao sistema).
pub fn cache() -> Result<PathBuf, String> {
    Ok(pastas()?.cache.clone())
}

/// Pasta Música da pessoa.
pub fn musica() -> Result<PathBuf, String> {
    pastas()?.musica.clone().ok_or_else(|| "Pasta de música do sistema não encontrada.".to_string())
}
