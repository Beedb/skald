//! Motor do Skáld: banco, player, fila, histórico… sem depender do Tauri, para o Android
//! Auto e o widget tocarem com o app fechado (plano em `docs/motor-android.md`).
//!
//! Regra: nada aqui (nem em `caminhos.rs`) usa o Tauri; o teste `independe_da_interface` confere.
//!
//! O `Motor` guarda os estados compartilhados (banco, player, fila, histórico…) num mapa por
//! tipo, como o `manage`/`state` da interface, e avisa os ouvintes dos eventos. Quem liga
//! primeiro (a tela, ou no Android o serviço do carro/widget) cria; os outros recebem o mesmo.

use rusqlite::Connection;
use std::any::{Any, TypeId};
use std::collections::HashMap;
use std::sync::{Arc, OnceLock, RwLock};

/// Ouvinte de eventos: nome (o mesmo que a tela escuta) e conteúdo em JSON.
pub type Ouvinte = Arc<dyn Fn(&str, &serde_json::Value) + Send + Sync>;

pub struct Motor {
    estados: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
    ouvintes: RwLock<Vec<(u64, Ouvinte)>>,
    proximo_id: std::sync::atomic::AtomicU64,
}

/// Monta o motor antes de ele ir para o `Arc` (os estados não mudam depois).
#[derive(Default)]
pub struct Montagem {
    estados: HashMap<TypeId, Box<dyn Any + Send + Sync>>,
}

impl Montagem {
    pub fn guardar<T: Send + Sync + 'static>(&mut self, valor: T) -> &mut Self {
        self.estados.insert(TypeId::of::<T>(), Box::new(valor));
        self
    }

    pub fn pronto(self) -> Motor {
        Motor { estados: self.estados, ouvintes: RwLock::new(Vec::new()), proximo_id: Default::default() }
    }
}

impl Motor {
    /// Estado guardado na montagem. Faltar um é erro de programação (como na interface).
    pub fn state<T: Send + Sync + 'static>(&self) -> &T {
        self.try_state::<T>().unwrap_or_else(|| panic!("estado ausente no motor: {}", std::any::type_name::<T>()))
    }

    pub fn try_state<T: Send + Sync + 'static>(&self) -> Option<&T> {
        self.estados.get(&TypeId::of::<T>()).and_then(|b| b.downcast_ref::<T>())
    }

    /// Avisa todos os ouvintes, fora de qualquer trava; um ouvinte que entra em pânico não
    /// derruba a reprodução.
    pub fn emit<S: serde::Serialize>(&self, nome: &str, conteudo: S) -> Result<(), String> {
        let valor = serde_json::to_value(conteudo).map_err(|e| e.to_string())?;
        let lista: Vec<Ouvinte> = match self.ouvintes.read() {
            Ok(l) => l.iter().map(|(_, f)| f.clone()).collect(),
            Err(_) => return Ok(()),
        };
        for f in lista {
            let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(nome, &valor)));
        }
        Ok(())
    }

    /// Passa a receber os eventos; devolve o número para `cancelar`.
    pub fn ouvir(&self, f: impl Fn(&str, &serde_json::Value) + Send + Sync + 'static) -> u64 {
        let id = self.proximo_id.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
        if let Ok(mut l) = self.ouvintes.write() {
            l.push((id, Arc::new(f)));
        }
        id
    }

    #[cfg_attr(not(target_os = "android"), allow(dead_code))]
    pub fn cancelar(&self, id: u64) {
        if let Ok(mut l) = self.ouvintes.write() {
            l.retain(|(i, _)| *i != id);
        }
    }
}

static MOTOR: OnceLock<Arc<Motor>> = OnceLock::new();

/// O motor do processo, se já foi ligado.
pub fn obter() -> Option<Arc<Motor>> {
    MOTOR.get().cloned()
}

/// Guarda o motor do processo. Se outro já foi guardado, vale o primeiro (devolvido).
pub fn instalar(m: Motor) -> Arc<Motor> {
    let _ = MOTOR.set(Arc::new(m));
    MOTOR.get().cloned().expect("motor instalado")
}

/// Liga o motor uma vez por processo: quem chegar depois recebe o mesmo.
static LIGANDO: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn ligar_uma_vez(criar: impl FnOnce() -> Result<Arc<Motor>, String>) -> Result<Arc<Motor>, String> {
    let _g = LIGANDO.lock().map_err(|_| "Motor indisponível.".to_string())?;
    if let Some(m) = obter() {
        return Ok(m);
    }
    criar()
}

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

    /// O motor sobe sem a tela (pastas, banco com as migrações, player) e toca sozinho: lista, avançar, voltar, histórico, eventos e retomar.
    #[test]
    fn toca_sozinho() {
        use std::time::{Duration, Instant};
        if crate::player::gst_iniciar().is_err() {
            return;
        }
        let raiz = crate::teste_util::pasta("skald-motor-toca");
        let m = crate::iniciar_motor(super::Pastas {
            dados: raiz.join("dados"),
            cache: raiz.join("cache"),
            musica: Some(raiz.join("Música")),
        })
        .unwrap();
        // Ligar de novo devolve o mesmo motor.
        let outro = crate::iniciar_motor(super::Pastas { dados: raiz.join("x"), cache: raiz.join("y"), musica: None }).unwrap();
        assert!(std::sync::Arc::ptr_eq(&m, &outro));
        let versao: i64 = m.state::<crate::db::Db>().0.lock().unwrap().pragma_query_value(None, "user_version", |r| r.get(0)).unwrap();
        assert_eq!(versao, crate::db::versao_atual());
        assert!(crate::caminhos::dados().unwrap().join("skald.db").is_file());
        m.state::<crate::player::Player>().silenciar_para_teste();
        let eventos = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let ev = eventos.clone();
        let ouvinte = m.ouvir(move |nome, _| ev.lock().unwrap().push(nome.to_string()));
        let musicas = raiz.join("músicas");
        std::fs::create_dir_all(&musicas).unwrap();
        let (a, b) = (musicas.join("a.wav"), musicas.join("b.wav"));
        crate::teste_util::wav(&a, 44_100 * 4, 1);
        crate::teste_util::wav(&b, 44_100 * 4, 2);
        let db = m.state::<crate::db::Db>().clone();
        crate::import::importar_arquivos(&db.0, &[a.clone(), b.clone()]).unwrap();
        let id_de = |p: &std::path::Path| -> i64 {
            db.0.lock().unwrap().query_row("SELECT id FROM media WHERE path = ?1", [p.to_string_lossy()], |r| r.get(0)).unwrap()
        };
        let (ia, ib) = (id_de(&a), id_de(&b));
        let atual = || m.state::<crate::FilaState>().0.lock().unwrap().atual();
        let tocando = |id: i64| {
            let ate = Instant::now() + Duration::from_secs(10);
            while Instant::now() < ate {
                let e = m.state::<crate::player::Player>().estado();
                if e.id == Some(id) && e.estado == crate::player::Estado::Tocando {
                    return;
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            panic!("{id} não começou a tocar");
        };
        crate::tocar_lista(&m, vec![ia, ib], 0).unwrap();
        tocando(ia);
        assert_eq!(atual(), Some(ia));
        std::thread::sleep(Duration::from_millis(1200));
        crate::avancar(&m, false).unwrap();
        tocando(ib);
        assert_eq!(atual(), Some(ib));
        // Antes de 3 s, "anterior" volta para a música anterior.
        crate::voltar(&m).unwrap();
        tocando(ia);
        assert_eq!(atual(), Some(ia));
        let _ = m.state::<crate::player::Player>().pausar();
        std::thread::sleep(Duration::from_millis(600));
        let conn = db.0.lock().unwrap();
        let sessoes: i64 = conn.query_row("SELECT COUNT(*) FROM play_history WHERE media_id = ?1", [ia], |r| r.get(0)).unwrap();
        assert!(sessoes >= 1, "histórico sem a primeira música");
        let retomar = crate::settings::retomar(&conn).unwrap().expect("retomar não gravado");
        assert!(retomar.contains(&ia.to_string()));
        drop(conn);
        let nomes = eventos.lock().unwrap().clone();
        for n in ["fila-mudou", "player-estado", "historico-mudou"] {
            assert!(nomes.iter().any(|e| e == n), "faltou o evento {n}: {nomes:?}");
        }
        m.cancelar(ouvinte);
    }
}
