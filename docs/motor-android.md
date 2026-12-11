# Motor do Skáld fora do Tauri (Android Auto e widget com o app fechado)

Plano de 2026-11-25. Objetivo: no Android, o Android Auto e o widget tocam música mesmo com o
app fechado (processo morto ou só o serviço vivo), sem abrir a tela. No Linux e no Windows nada
muda para quem usa.

## Por que hoje não dá

- O banco, o player, a fila, o histórico, o "retomar" e o temporizador só nascem no
  `setup` do Tauri (`lib.rs`, `run()`), guardados com `app.manage(...)`. Toda a lógica de
  reprodução recebe `&AppHandle` e lê o estado com `app.state::<...>()`. São 148 chamadas a
  `.state::<>` e 130 a `AppHandle` no `lib.rs`, mais `watch.rs`, `rganalise.rs`,
  `mpris.rs`, `midia_android.rs` e `caminhos.rs`.
- No Android o `run()` só roda quando a primeira atividade abre
  (`WryActivity` → `Rust.onFirstActivityCreate`). Abrir a atividade pelo serviço é barrado
  (`BAL_BLOCK`). Subir o Tauri sem tela trava em `register_android_plugin`, que espera uma
  atividade (etapa 62 do CLAUDE.md).
- Por isso o `MidiaService` guarda o item escolhido no carro (`pendente`) e só toca quando a
  pessoa abre o app (`Midia.pronto` → `motorPronto`).

O que já existe: `Motor.preparar` (GStreamer com o `applicationContext`, `skald_lib` e
`Midia.iniciarNativo`), `caminhos.rs` com as pastas vindas do Kotlin, e `midia_android` com a
`JavaVM` e a classe `Midia` guardadas sem `ndk_context`.

## Ideia central

O **motor** é uma estrutura única por processo que não conhece o Tauri:

```rust
pub struct Motor {
    pub db: Mutex<Connection>,
    pub player: Player,
    pub fila: Mutex<Fila>,
    pub origem: Mutex<Option<Origem>>,
    pub historico: Mutex<Option<history::Sessao>>,
    pub retomar: Mutex<RetomarControle>,
    pub gapless: Mutex<Option<Pendente>>,
    pub temporizador: Mutex<Temporizador>,
    pub notificada: Mutex<Option<i64>>,
    pub downloads: Mutex<HashSet<i64>>,
    pub pastas: Pastas,              // dados, cache, música
    avisos: Avisos,                  // quem quer saber dos eventos
}

static MOTOR: OnceLock<Arc<Motor>> = OnceLock::new();
pub fn iniciar(pastas: Pastas) -> Result<Arc<Motor>, String>   // idempotente
pub fn obter() -> Option<Arc<Motor>>
```

- **Quem liga primeiro, liga para todos.** No Android pode ser o serviço (carro ou widget)
  ou a tela. Quando a tela abre depois, o `setup` do Tauri chama `motor::iniciar` e recebe o
  motor que já está tocando. Não abre o banco de novo nem cria outro player.
- **Eventos por assinatura**, não por `app.emit`. O motor publica um `Evento` e cada
  "ouvinte" decide o que fazer:
  - o Tauri repassa para a tela com os **mesmos nomes de hoje** (`player-estado`,
    `fila-mudou`, `playlists-mudou`…), então o front-end não muda;
  - o Android atualiza a notificação, o widget e o Android Auto (`Midia.atualizar`,
    `Midia.playlists`), com ou sem tela;
  - no desktop, o MPRIS/SMTC.
- **Os comandos do Tauri viram uma camada fina.** O nome, os parâmetros e o retorno ficam
  iguais. O corpo passa a chamar o motor:

  ```rust
  #[tauri::command]
  fn next_track(m: State<Arc<Motor>>) -> Result<(), String> { m.avancar(false) }
  ```

- **Fica só no Tauri** o que precisa de janela ou de plugin:
  - diálogos (`tauri_plugin_dialog`);
  - leitura de `content://` pelo `tauri_plugin_fs` (M3U, backup);
  - o opener;
  - bandeja, eventos de janela e o HWND do SMTC no Windows;
  - as tarefas da tela (`TarefasDaTela`).

### Eventos

```rust
pub enum Evento {
    PlayerEstado(EstadoPlayer), PlayerErro(String),
    Fila, Playlists, Historico, Podcasts, Audiolivros, Categorias,
    Biblioteca(ImportResumo), Temporizador(Option<..>),
    PodcastDownload(..), SincronizacaoProgresso(..), MprisMudou,
}
```

`Avisos` é um `RwLock<Vec<(u64, Box<dyn Fn(&Evento) + Send + Sync>)>>` com `assinar(f) -> id`
e `cancelar(id)`. Avisar nunca bloqueia nem trava: chama cada ouvinte fora das travas do
motor, e um ouvinte que entra em pânico não derruba a reprodução (`catch_unwind`).

O ouvinte do Tauri é cancelado quando a tela some (no Android, `onWebviewDestroy` ou
`RunEvent::Exit`). Assim o motor não tenta falar com uma WebView que já morreu.

### Onde fica o código

- `src/motor/mod.rs`: `Motor`, `Pastas`, `iniciar`/`obter`, `Evento`/`Avisos`.
- `src/motor/reproducao.rs`: `tocar_id`, `avancar`, `voltar`, `tocar_lista`,
  `preparar_proxima`, `concluir_transicao`, `ganho_de`, `velocidade_de`, `continuacao`,
  `definir_origem`, `incluir_novas`.
- `src/motor/sessao.rs`: histórico (`iniciar/encerrar/acompanhar_sessao`) e retomar
  (`salvar/acompanhar_retomar`, `retomar_reproducao`).
- `src/motor/temporizador.rs`: `aplicar/contar/encerrar/retomar_temporizador`.
- `src/motor/biblioteca.rs`: `importar_pasta`, `biblioteca_mudou`, `reconciliar_movidos`,
  `depois_de_remover`, que o `watch.rs` usa.
- `lib.rs`: só `run()`, os `#[tauri::command]` (finos) e a ponte de eventos.

Regra: **nada dentro de `src/motor/` faz `use tauri`**. Um teste confere com `grep` em
`src/motor` e falha se aparecer `tauri::`. Assim a separação não se desfaz aos poucos.

Separar num crate próprio (`skald-motor`, sem a dependência `tauri`) seria uma garantia do
compilador, mas mexe no workspace e no build do Android (`skald_lib` carregada pelo
Kotlin). Fica como etapa final opcional.

## Etapas

Uma etapa por commit. Ao fim de cada uma, `cargo test` passa, o app abre e toca no Linux, e
nada muda para quem usa. O Android só muda de comportamento na etapa 7.

### 1. Teste do motor sem tela (rede de segurança) — feita em 2026-11-25

Feito: `src/motor/mod.rs` com `independe_da_interface` (falha se `src/motor/*` ou `caminhos.rs` usarem o Tauri) e `sobe_sozinho` (pastas, banco com as migrações e player sem Tauri). O teste de tocar/avançar/histórico não dá para escrever contra o código atual, que pede `&AppHandle`: entra na etapa 5, junto com a reprodução no motor.

Plano original:

Antes de mexer, um teste em `src/motor` (por enquanto contra o código atual, via funções
auxiliares) que:

- abre um banco temporário;
- importa dois WAVs (`teste_util::wav`);
- toca o primeiro, avança, volta e confere o histórico gravado, a fila e o "retomar".

Depois de cada etapa ele precisa continuar passando. Com o motor pronto, ele passa a usar só
`motor::iniciar` (prova de que o motor sobe sem Tauri, também no CI do Windows).

### 2. Pastas sem `AppHandle` — feita em 2026-11-25

Feito: `caminhos::Pastas` + `definir` (a primeira vale; no Android o Kotlin chega antes), `dados()`/`cache()`/`musica()` sem parâmetro; `motor::abrir_banco(pastas)` (cria a pasta, abre o banco, aponta capas e letras) usado pelo `setup`. Testado: `cargo test` (133), app abre no Linux com o banco de sempre, APK debug compila.

Plano original:

- `caminhos::Pastas { dados, cache, musica }`.
- No desktop o `setup` monta as pastas com `app.path()` e entrega ao motor. No Android elas
  vêm de `Midia.iniciarNativo`, como hoje.
- `caminhos::dados/cache/musica(app)` saem; quem usa passa a ler `motor.pastas`.
- Pequeno e seguro: o desktop continua com os mesmos caminhos.

### 3. `Motor` + `iniciar` idempotente

**Feita (2026-12-11), com uma diferença do plano:** os estados não viraram campos; o `Motor`
é um mapa de tipos com `state::<T>()`/`try_state` (como o do Tauri) e `motor::Montagem`.
`FilaState`, `Db`, `Player` etc. seguem existindo, agora `Clone` com `Arc` por dentro, e o
`setup` faz `app.manage(motor.state::<T>().clone())`: os comandos não mudaram. Tudo sobe em
`iniciar_motor(pastas)` (`lib.rs`), via `motor::ligar_uma_vez` (serializado; quem chega
depois recebe o mesmo motor); o callback do player usa `motor::obter()`.

- Criar `src/motor/mod.rs` com a estrutura e mover para `motor::iniciar` tudo o que o
  `setup` faz e que não é janela:
  - abrir o banco e definir as pastas de capas e letras;
  - criar os estados, criar o `Player` e aplicar crossfade, normalização, equalizador e
    saída;
  - restaurar aleatório e repetir;
  - `retomar_reproducao` e `retomar_temporizador`.
- O callback do player passa a ser `move |estado| motor.ao_mudar(estado)` (via `Weak`, para
  não criar ciclo).
- **Transição barata:** o `setup` faz `app.manage(motor.clone())` e uma função
  `fn m(app: &AppHandle) -> Arc<Motor>` substitui cada `app.state::<FilaState>()`,
  `app.state::<db::Db>()` etc. por `m(app).fila`, `m(app).db`… É uma troca mecânica, que se
  faz por arquivo e não muda a lógica.
- `FilaState`, `HistoricoState`, `OrigemState`, `RetomarState`, `GaplessState`,
  `TemporizadorState`, `NotificadaState` e `DownloadsState` deixam de existir. `db::Db` vira
  o campo `db`.
- Comandos com `State<db::Db>`/`State<FilaState>` passam a receber `State<Arc<Motor>>`.

### 4. Eventos

**Feita (2026-12-11), mais simples que o plano:** sem `Evento` tipado. `motor.emit(nome,
conteúdo)` com os mesmos nomes de hoje, `motor.ouvir(Fn(&str, &Value))` e `cancelar(id)`.
No `setup` um ouvinte repassa todo evento do motor à tela (`h.emit`) e, com
`player-estado`, chama `notificar_troca` e o MPRIS. Os eventos da reprodução e
`playlists-mudou` saem pelo motor; os demais seguem por `app.emit` (só a tela os usa).

- `Evento` + `Avisos`, e trocar os ~70 `app.emit(...)` por `motor.avisar(Evento::...)`.
- No `setup`, um ouvinte do Tauri traduz cada `Evento` para o nome e o conteúdo de hoje
  (tabela única em `lib.rs`).
- Conferir na tela: player, fila, playlists, podcasts, audiolivros, categorias, temporizador,
  sincronização e download de podcast continuam atualizando sozinhos.

### 5. Reprodução só com `&Motor`

**Feita (2026-12-11):** a cadeia recebe `&Ctx` (`type Ctx = Arc<Motor>`) e continua em
`lib.rs` (não houve divisão em `reproducao.rs`/`sessao.rs`). Versões do motor:
`tocar_playlist`, `tocar_album`, `tocar_artista`, `tocar_lista`, `alternar`, `avancar`,
`voltar`. Teste `motor::toca_sozinho`.

- A cadeia que o callback do player e os botões usam passa de `&AppHandle` para `&Motor`.
  Inclui todas as funções de `reproducao.rs`, `sessao.rs` e `temporizador.rs` acima, mais
  `notificar_troca` (a notificação do desktop vira um ouvinte do Tauri, porque precisa saber
  se a janela está em foco).
- `play_playlist`, `play_album`, `play_artist`, `play_mix`, `play_episode`,
  `play_audiobook` e `tocar_lista` ganham uma versão do motor, e o comando só chama.
- Ao fim desta etapa a reprodução inteira roda sem Tauri. O teste da etapa 1 passa a usar só
  o motor.

### 6. Módulos que ainda pedem `AppHandle`

**Feita no Android (2026-12-11):** `midia_android.rs` sem `AppHandle`; `ligar(&motor)`
(chamado por `iniciar_motor`) registra a notificação e o widget como ouvintes do motor;
`comando`, `navegar` e `tocar_do_carro` usam o motor. No desktop o MPRIS, o `Vigia` e o
`rganalise` continuam no `setup` (só existem com a janela; não atrapalham).

- `midia_android.rs`:
  - o `static APP: OnceLock<AppHandle>` sai, e `Midia.comando`, `Midia.navegar` e
    `tocar_do_carro` usam `motor::obter()`;
  - `Mpris::atualizar` vira um ouvinte de `Evento::PlayerEstado`, e `publicar_playlists` um
    ouvinte de `Evento::Playlists`, registrados pelo próprio motor no Android (não pelo
    Tauri). Assim a notificação e o widget funcionam sem tela.
- `mpris.rs` (Linux/Windows): recebe `Arc<Motor>`. No Windows o HWND continua vindo do
  `setup`, que chama `mpris::iniciar(motor, hwnd)`.
- `watch.rs` (`Vigia`) e `rganalise.rs`: recebem `Arc<Motor>` e chamam
  `motor::biblioteca::biblioteca_mudou`.
- Testar no Linux: MPRIS (`busctl … PlayPause`), monitoramento de pasta, análise do
  ReplayGain. No Android, com o app aberto: notificação, widget e Android Auto como hoje.

### 7. Android: ligar o motor pelo serviço

**Feita (2026-12-11):** JNI `Midia.iniciarMotor()`; `comando` e `navegar` ligam o motor se
ele não existe (`motor_do_processo`, com as pastas de `caminhos::definidas()`) e esperam o
"retomar" (`RetomadoState`, até 8 s). `MidiaService.onCreate` chama `Motor.preparar`;
`onGetRoot` liga o motor e `onLoadChildren` espera até 20 s por `Midia.pronto` (sem o item
"Abra o Skáld"); o `pendente` saiu. O widget carrega o Rust e manda o comando, sem abrir a tela.

- Novo JNI `Midia.iniciarMotor()`:
  - chama `Motor.preparar(ctx)` (já existe);
  - numa thread, chama `motor::iniciar(pastas do Android)` e registra os ouvintes do
    Android;
  - no fim publica as playlists, o que liga `Midia.pronto` e chama `motorPronto()`, como
    hoje.
- Quem chama:
  - `MidiaService.onCreate`, quando o Android Auto se conecta (`onGetRoot`);
  - `WidgetPlayer.onReceive`, nos botões do widget;
  - a notificação de mídia.
- `MidiaService.onGetRoot`: no lugar do item "Abra o Skáld no celular", liga o motor e
  devolve a raiz normal (`onLoadChildren` com `result.detach()` espera o motor ficar pronto).
- `pendente` continua existindo, mas agora toca quando o **motor** fica pronto, não quando a
  tela abre.
- Widget sem o motor vivo: liga o motor e executa o botão, em vez de abrir o app. O Android
  permite iniciar um serviço em primeiro plano a partir de um toque no widget (é interação
  da pessoa), mas é preciso conferir no S24+ (Android 14+).
- `run()` do Tauri no Android: o `setup` usa `motor::iniciar`, que devolve o motor já vivo,
  e só registra o ouvinte da tela. Quando a WebView é destruída (`onWebviewDestroy` ou
  `RunEvent::Exit`), cancela o ouvinte. O motor e a música continuam.
- O processo fica vivo enquanto o `MidiaService` está em primeiro plano (tocando). Pausado
  e sem tela, o Android pode matar o processo; ao voltar, o motor sobe de novo e o
  "retomar" leva para o mesmo ponto.

### 8. Testes no Android (S24+ e DHU)

**Feita (2026-12-11, S24+ com Android 14+ e DHU 2.1), todos passaram:** 1 widget com o
processo morto toca sem abrir tela; 2 DHU com o app fechado mostra a biblioteca e toca a
playlist (próxima pelo carro também); 3 abrir a tela tocando mostra música, posição e fila
(mesmo processo; tela e teclas de mídia controlam o mesmo player); 4 tirar dos recentes
tocando: continua, e reabrir recria a janela (`prevent_exit` no `ExitRequested` +
`Midia.telaAberta` → `reabrir_tela`); 5 pausado, processo derrubado (`am crash`), play no
widget retoma do ponto exato; 6 histórico e "Playlists tocadas recentemente" certos depois;
7 foco de áudio pausa o Skáld quando outro app toca. Pegadinhas: `am force-stop` deixa o app
"parado" e o Android não entrega nem o toque do widget (é do sistema); o widget não é
exportado, então só dá para testar tocando na tela (`input tap`); `am kill` não mata com o
serviço em primeiro plano; comandos do DHU pela entrada padrão (`tap x y`,
`screenshot arquivo.png`) com um FIFO no lugar do `tail -f /dev/null`.

1. "Forçar parada" no app → botão tocar do widget: toca, notificação aparece, nenhuma tela
   abre.
2. Forçar parada → DHU (Android Auto) → Playlists → tocar uma: toca direto, sem "Abra o
   Skáld".
3. Tocando pelo carro, abrir o app: a tela mostra a música, a posição e a fila certas
   (`player_state` e `get_queue` ao abrir). Os botões da tela e do carro controlam o mesmo
   player.
4. Fechar a tela (tirar dos recentes) com música tocando: continua tocando. Reabrir: tudo
   igual.
5. Pausar, deixar o Android matar o processo (`adb shell am kill com.skald.app`) e tocar de
   novo pelo widget: retoma do ponto certo.
6. Histórico, "continuar tocando", podcast (posição por episódio) e audiolivro tocados sem
   tela aparecem certos na tela depois.
7. Foco de áudio e fone desconectado continuam pausando (`Foco.kt`).

E no desktop (Linux e Windows): a lista de testes da Fase 7 (36 a 41), MPRIS/SMTC, bandeja,
temporizador, gapless/crossfade, podcasts e sincronização.

### 9. (Opcional) Resto dos comandos e crate separado

- Mover aos poucos os corpos dos outros comandos (playlists, coleção, estatísticas, letras,
  enriquecer, sincronização, backup) para funções do motor. Não é necessário para o carro e
  o widget, mas deixa o `lib.rs` só com a camada do Tauri e habilita, por exemplo, navegar
  por podcasts e audiolivros no Android Auto.
- Se valer a pena: `skald-motor` como crate do workspace, sem a dependência `tauri`.

## Cuidados

- **Ordem das travas:** manter a de hoje (fila antes do banco onde já é assim; nunca mudar o
  estado de um `playbin` segurando `Interno`, regra do `player.rs`). Avisar ouvintes sempre
  sem travas seguras.
- **Um banco só por processo:** o motor é o único dono da `Connection`. O Drive, a pasta de
  dados e a importação usam `motor.db`, nunca abrem outra.
- **GStreamer:** `gst::init` uma vez (o `Motor.preparar` já garante no Android; no desktop,
  `player::gst_iniciar`).
- **Windows não pode quebrar:** cada etapa compila no CI (`windows.yml`). Rodar o teste do
  motor lá também. No PC Windows, conferir SMTC e bandeja depois das etapas 5 e 6.
- **Front-end:** não muda. Os nomes dos comandos e dos eventos são o contrato.
- **Tamanho:** as etapas 3 a 5 mexem em boa parte do `lib.rs` (3.361 linhas). Fazer por
  blocos (fila, sessão, temporizador, podcasts…), com commit e teste a cada bloco.

## Estimativa

| Etapa | Tamanho | Risco |
|---|---|---|
| 1 Teste sem tela | pequeno | baixo |
| 2 Pastas | pequeno | baixo |
| 3 Motor e estados | grande (mecânico) | médio |
| 4 Eventos | médio | baixo |
| 5 Reprodução com `&Motor` | grande | médio |
| 6 MPRIS, Vigia, rganalise, midia_android | médio | médio |
| 7 Android pelo serviço | médio | alto (regras do Android para serviços) |
| 8 Testes | médio | — |
| 9 Resto (opcional) | grande | baixo |

Ordem de valor: as etapas 1 a 6 não mudam nada visível, mas cada uma é segura sozinha. A
etapa 7 entrega o carro e o widget com o app fechado.
