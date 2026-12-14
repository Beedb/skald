import { useEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { openUrl } from "@tauri-apps/plugin-opener";
import { Check, Compass, Download, ExternalLink, Pause, Play, Search, X } from "lucide-react";
import { formatarDuracao } from "./Biblioteca";
import type { EstadoPlayer } from "./PlayerBar";

/** acervo::Licenca */
type Licenca = {
  tipo: "dominio_publico" | "creative_commons" | "outra" | "nao_informada";
  nome: string;
  url: string | null;
  comercial: boolean | null;
  derivadas: boolean | null;
};

type ItemBusca = {
  id: string;
  titulo: string;
  criador: string | null;
  data: string | null;
  licenca: Licenca;
  downloads: number | null;
  capa_url: string;
};

type Pagina = { total: number; pagina: number; itens: ItemBusca[] };

type Arquivo = {
  nome: string;
  extensao: string;
  formato: string;
  tamanho: number | null;
  original: boolean;
  url: string;
};

type Faixa = {
  titulo: string;
  artista: string | null;
  album: string | null;
  numero: number | null;
  duracao_ms: number | null;
  arquivos: Arquivo[];
  ouvir: number;
  baixar: number | null;
};

type Item = {
  id: string;
  titulo: string;
  criador: string | null;
  data: string | null;
  descricao: string | null;
  licenca: Licenca;
  colecoes: string[];
  restrito: boolean;
  capa_url: string;
  pagina_url: string;
  faixas: Faixa[];
};

type Filtro = "todas" | "livres" | "dominio_publico";

type ProgressoDescobrir = { item: string; arquivo: string; indice: number; quantos: number; feito: number; total: number | null };
type ResumoDescobrir = { baixados: number; ja_tinha: number; falhas: string[]; cancelado: boolean };

/** Downloads em andamento por item: continuam se a pessoa sair da tela e voltar. */
const downloads = new Map<string, Promise<ResumoDescobrir>>();
/** Último progresso de cada item, para mostrar ao voltar. */
const ultimoProgresso = new Map<string, ProgressoDescobrir>();

function plural(n: number, um: string, varios: string) {
  return `${n} ${n === 1 ? um : varios}`;
}

function textoResumo(r: ResumoDescobrir) {
  const partes = [];
  if (r.baixados) partes.push(`${plural(r.baixados, "música baixada", "músicas baixadas")} para Música/Skáld/Downloads`);
  if (r.ja_tinha) partes.push(`${plural(r.ja_tinha, "já estava", "já estavam")} na biblioteca`);
  if (r.cancelado) partes.push("download interrompido");
  if (!partes.length && !r.falhas.length) partes.push("Nada para baixar");
  let t = partes.join("; ");
  t = t.charAt(0).toUpperCase() + t.slice(1) + ".";
  if (r.falhas.length) t += ` Não deu para baixar: ${r.falhas.join("; ")}`;
  return t;
}

/** Última busca, para voltar à tela do jeito que estava. */
const memoria: { texto: string; filtro: Filtro; resultado: Pagina | null; aberto: string | null } = {
  texto: "",
  filtro: "todas",
  resultado: null,
  aberto: null,
};

function mb(bytes: number) {
  return bytes >= 1e9 ? `${(bytes / 1e9).toFixed(1).replace(".", ",")} GB` : `${Math.max(1, Math.round(bytes / 1e6))} MB`;
}

function ano(data: string | null) {
  return data ? data.slice(0, 4) : null;
}

const ABERTA = (l: Licenca) => l.tipo === "dominio_publico" || l.tipo === "creative_commons";

function ChipLicenca({ l }: { l: Licenca }) {
  const dica =
    l.tipo === "nao_informada"
      ? "Quem publicou não informou a licença. Confira na página do item antes de usar."
      : [
          l.comercial === false ? "Sem uso comercial" : l.comercial ? "Permite uso comercial" : null,
          l.derivadas === false ? "sem obras derivadas" : null,
        ]
          .filter(Boolean)
          .join(", ") || l.nome;
  return (
    <span className={"chip-licenca " + (ABERTA(l) ? "livre" : l.tipo === "nao_informada" ? "sem" : "")} title={dica}>
      {l.nome}
    </span>
  );
}

/** Capa do item (serviço de imagens do Archive); some se não carregar. */
function CapaItem({ url, grande }: { url: string; grande?: boolean }) {
  const [falhou, setFalhou] = useState(false);
  return (
    <div className={"capa-descobrir" + (grande ? " grande" : "")}>
      {!falhou && <img src={url} alt="" loading="lazy" draggable={false} onError={() => setFalhou(true)} />}
      {falhou && <Compass size={grande ? 48 : 20} aria-hidden="true" />}
    </div>
  );
}

/** Prévia: um <audio> fora do player do Skáld (não entra em fila, histórico nem estatísticas). */
function usePrevia(onErro: (m: string) => void) {
  const audio = useRef<HTMLAudioElement | null>(null);
  const [tocando, setTocando] = useState<string | null>(null);
  /** Segundos tocados e duração informada pelo áudio (pode faltar em streaming). */
  const [tempo, setTempo] = useState({ atual: 0, duracao: 0 });
  const [carregando, setCarregando] = useState(false);

  useEffect(() => {
    const a = new Audio();
    a.preload = "none";
    audio.current = a;
    const fim = () => setTocando(null);
    const tempo = () => {
      if (a.currentTime > 0) setCarregando(false);
      setTempo({ atual: a.currentTime, duracao: Number.isFinite(a.duration) ? a.duration : 0 });
    };
    const tocou = () => setCarregando(false);
    const erro = () => {
      if (!a.src) return;
      setTocando(null);
      setCarregando(false);
      onErro("Não foi possível tocar a prévia. Verifique a conexão.");
    };
    a.addEventListener("ended", fim);
    a.addEventListener("timeupdate", tempo);
    a.addEventListener("error", erro);
    a.addEventListener("playing", tocou);
    // O player do Skáld voltou a tocar: a prévia para.
    const parar = listen<EstadoPlayer>("player-estado", (e) => {
      if (e.payload.estado === "tocando" && !a.paused) {
        a.pause();
        setTocando(null);
      }
    });
    return () => {
      a.pause();
      a.removeAttribute("src");
      a.load();
      parar.then((f) => f());
    };
  }, []);

  function alternar(url: string) {
    const a = audio.current;
    if (!a) return;
    if (tocando === url) {
      a.pause();
      setTocando(null);
      return;
    }
    invoke("player_pause").catch(() => {});
    if (a.src !== url) {
      a.src = url;
      setTempo({ atual: 0, duracao: 0 });
    }
    setTocando(url);
    setCarregando(true);
    a.play().catch((e) => {
      if (String(e).includes("AbortError")) return;
      setTocando(null);
      setCarregando(false);
      onErro("Não foi possível tocar a prévia. Verifique a conexão.");
    });
  }

  /** Fração tocada; sem duração do áudio, usa a da faixa (ms). */
  const progresso = (duracaoMs: number | null) => {
    const d = tempo.duracao || (duracaoMs ?? 0) / 1000;
    return d > 0 ? Math.min(1, tempo.atual / d) : 0;
  };

  return { tocando, carregando, progresso, alternar };
}

export default function Descobrir({ onErro }: { onErro: (m: string) => void }) {
  const [texto, setTexto] = useState(memoria.texto);
  const [filtro, setFiltro] = useState<Filtro>(memoria.filtro);
  const [resultado, setResultado] = useState<Pagina | null>(memoria.resultado);
  const [buscando, setBuscando] = useState(false);
  const [aberto, setAberto] = useState<string | null>(memoria.aberto);
  const previa = usePrevia(onErro);

  useEffect(() => {
    Object.assign(memoria, { texto, filtro, resultado, aberto });
  }, [texto, filtro, resultado, aberto]);

  async function buscar(pagina = 1, f: Filtro = filtro) {
    if (!texto.trim()) return;
    setBuscando(true);
    try {
      const p = await invoke<Pagina>("discover_search", { texto, licenca: f, pagina });
      setResultado((r) => (pagina > 1 && r ? { ...p, itens: [...r.itens, ...p.itens] } : p));
    } catch (e) {
      onErro(String(e));
    } finally {
      setBuscando(false);
    }
  }

  if (aberto) {
    return <ItemView id={aberto} onVoltar={() => setAberto(null)} onErro={onErro} previa={previa} />;
  }

  return (
    <section className="colecao descobrir">
      <div className="podcasts-topo">
        <h2>
          Descobrir
        </h2>
      </div>
      <form
        className="busca-descobrir"
        onSubmit={(e) => {
          e.preventDefault();
          buscar(1);
        }}
      >
        <div className="assinar-linha">
          <input
            type="search"
            placeholder="Artista, álbum, gênero…"
            aria-label="Buscar no Internet Archive"
            value={texto}
            onChange={(e) => setTexto(e.target.value)}
            autoFocus={!resultado}
          />
          <select
            value={filtro}
            aria-label="Licença"
            onChange={(e) => {
              const f = e.target.value as Filtro;
              setFiltro(f);
              if (resultado) buscar(1, f);
            }}
          >
            <option value="todas">Todas as licenças</option>
            <option value="livres">Só licenças livres</option>
            <option value="dominio_publico">Só domínio público</option>
          </select>
          <button type="submit" className="primario" disabled={buscando || !texto.trim()}>
            <Search size={16} aria-hidden="true" />
            {buscando ? "Buscando…" : "Buscar"}
          </button>
        </div>
        <p className="nota">
          Acervo do Internet Archive (usa a internet). Cada item tem a sua licença.
        </p>
      </form>
      <div className="colecao-rolagem">
        {resultado && resultado.itens.length === 0 && <p className="vazio">Nada encontrado.</p>}
        {resultado && resultado.total > 0 && (
          <p className="detalhe contagem-descobrir">
            {resultado.total.toLocaleString("pt-BR")} {resultado.total === 1 ? "resultado" : "resultados"}
          </p>
        )}
        <ul className="lista-descobrir">
          {resultado?.itens.map((i) => (
            <li key={i.id}>
              <button onClick={() => setAberto(i.id)} title={i.titulo}>
                <CapaItem url={i.capa_url} />
                <span className="texto-episodio">
                  <span className="titulo">{i.titulo}</span>
                  <span className="detalhe">{[i.criador, ano(i.data)].filter(Boolean).join(" · ")}</span>
                </span>
                <ChipLicenca l={i.licenca} />
              </button>
            </li>
          ))}
        </ul>
        {resultado && resultado.itens.length < resultado.total && (
          <button className="mais-descobrir" onClick={() => buscar(resultado.pagina + 1)} disabled={buscando}>
            {buscando ? "Carregando…" : "Carregar mais"}
          </button>
        )}
      </div>
    </section>
  );
}

function ItemView({
  id,
  onVoltar,
  onErro,
  previa,
}: {
  id: string;
  onVoltar: () => void;
  onErro: (m: string) => void;
  previa: ReturnType<typeof usePrevia>;
}) {
  const [item, setItem] = useState<Item | null>(null);
  const [falha, setFalha] = useState<string | null>(null);
  const [descricaoAberta, setDescricaoAberta] = useState(false);
  const [baixados, setBaixados] = useState<Set<string>>(new Set());
  const [baixando, setBaixando] = useState(downloads.has(id));
  const [progresso, setProgresso] = useState<ProgressoDescobrir | null>(ultimoProgresso.get(id) ?? null);
  const [aviso, setAviso] = useState<string | null>(null);

  const recarregarBaixados = () =>
    invoke<string[]>("discover_downloaded", { id })
      .then((l) => setBaixados(new Set(l)))
      .catch(() => {});

  useEffect(() => {
    recarregarBaixados();
    const parar = listen<ProgressoDescobrir>("descobrir-download", (e) => {
      ultimoProgresso.set(e.payload.item, e.payload);
      if (e.payload.item === id) setProgresso(e.payload);
    });
    // Voltou à tela com um download em andamento: acompanha o fim.
    const ativo = downloads.get(id);
    if (ativo) acompanhar(ativo);
    return () => {
      parar.then((f) => f());
    };
  }, [id]);

  function acompanhar(p: Promise<ResumoDescobrir>) {
    setBaixando(true);
    p.then((r) => setAviso(textoResumo(r)))
      .catch((e) => onErro(String(e)))
      .finally(() => {
        setBaixando(false);
        setProgresso(null);
        recarregarBaixados();
      });
  }

  function baixar(arquivos: string[]) {
    if (!arquivos.length || downloads.has(id)) return;
    setAviso(null);
    const p = invoke<ResumoDescobrir>("discover_download", { id, arquivos }).finally(() => {
      downloads.delete(id);
      ultimoProgresso.delete(id);
    });
    downloads.set(id, p);
    acompanhar(p);
  }

  useEffect(() => {
    let valido = true;
    setItem(null);
    setFalha(null);
    invoke<Item>("discover_item", { id })
      .then((i) => valido && setItem(i))
      .catch((e) => valido && setFalha(String(e)));
    return () => {
      valido = false;
    };
  }, [id]);

  const paraBaixar = (item?.faixas ?? [])
    .filter((f) => f.baixar !== null && !baixados.has(f.arquivos[f.baixar].nome))
    .map((f) => f.arquivos[f.baixar!].nome);
  const tamanhoTudo = (item?.faixas ?? []).reduce(
    (t, f) => t + (f.baixar !== null && !baixados.has(f.arquivos[f.baixar].nome) ? (f.arquivos[f.baixar].tamanho ?? 0) : 0),
    0,
  );

  const abrir = (url: string) => openUrl(url.replace(/^http:/, "https:")).catch((e) => onErro(String(e)));

  return (
    <section className="colecao descobrir">
      <button className="voltar" onClick={onVoltar}>
        ← Descobrir
      </button>
      {falha && <p className="vazio">{falha}</p>}
      {!item && !falha && <p className="vazio">Carregando…</p>}
      {item && (
        <>
          <div className="cabecalho-colecao">
            <CapaItem url={item.capa_url} grande />
            <div className="info-album">
              <h2>{item.titulo}</h2>
              {item.criador && <p className="detalhe">{item.criador}</p>}
              <p className="detalhe">
                {[item.data, item.faixas.length > 0 && `${item.faixas.length} ${item.faixas.length === 1 ? "faixa" : "faixas"}`]
                  .filter(Boolean)
                  .join(" · ")}
              </p>
              <div className="acoes-album">
                {!item.restrito &&
                  item.faixas.length > 0 &&
                  (baixando ? (
                    <button onClick={() => invoke("discover_download_cancel", { id }).catch(() => {})}>
                      <X size={14} aria-hidden="true" />
                      Parar download
                    </button>
                  ) : (
                    <button className="primario" disabled={!paraBaixar.length} onClick={() => baixar(paraBaixar)}>
                      <Download size={14} aria-hidden="true" />
                      {paraBaixar.length === 0
                        ? "Tudo baixado"
                        : paraBaixar.length === item.faixas.length
                          ? `Baixar tudo${tamanhoTudo ? ` (${mb(tamanhoTudo)})` : ""}`
                          : `Baixar o resto (${paraBaixar.length})`}
                    </button>
                  ))}
                {item.licenca.url && item.licenca.url.includes("creativecommons.org/") ? (
                  <button className="link" title="Ver a licença" onClick={() => abrir(item.licenca.url!)}>
                    {item.licenca.nome}
                  </button>
                ) : (
                  item.licenca.tipo !== "nao_informada" && <ChipLicenca l={item.licenca} />
                )}
                <button onClick={() => abrir(item.pagina_url)}>
                  <ExternalLink size={14} aria-hidden="true" />
                  Página no Archive
                </button>
              </div>
              {baixando && progresso && (
                <p className="nota">
                  Baixando {progresso.indice + 1} de {progresso.quantos}
                  {progresso.total ? ` · ${Math.floor((progresso.feito / progresso.total) * 100)}%` : ` · ${mb(progresso.feito)}`}
                </p>
              )}
              {aviso && <p className="nota destaque">{aviso}</p>}
              {item.licenca.tipo === "nao_informada" && (
                <p className="nota destaque">Licença não informada: confira na página do item antes de usar.</p>
              )}
              {item.restrito && (
                <p className="nota destaque">Só para ouvir: quem publicou não permite baixar este item.</p>
              )}
              {item.descricao && (
                <p
                  className={"descricao-programa" + (descricaoAberta ? " aberta" : "")}
                  onClick={() => setDescricaoAberta((a) => !a)}
                  title={descricaoAberta ? undefined : "Clique para ler tudo"}
                >
                  {item.descricao}
                </p>
              )}
            </div>
          </div>
          <div className="colecao-rolagem">
            {item.faixas.length === 0 && <p className="vazio">Nenhuma faixa em formato que o Skáld toca.</p>}
            <ol className="episodios">
              {item.faixas.map((f, n) => {
                const url = f.arquivos[f.ouvir]?.url;
                const ativa = url !== undefined && previa.tocando === url;
                const formatos = [...new Set(f.arquivos.map((a) => a.extensao.toUpperCase()))].join(", ");
                const baixavel = f.baixar !== null ? f.arquivos[f.baixar] : null;
                const jaBaixada = baixavel !== null && baixados.has(baixavel.nome);
                const nesta = baixando && progresso !== null && baixavel !== null && progresso.arquivo === baixavel.nome;
                return (
                  <li key={n} className={ativa ? "atual" : ""}>
                    <button
                      className="tocar-episodio"
                      onClick={() => url && previa.alternar(url)}
                      aria-label={(ativa ? "Parar a prévia de " : "Ouvir ") + f.titulo}
                      title={ativa ? "Parar" : "Ouvir antes"}
                    >
                      {ativa ? <Pause size={14} fill="currentColor" /> : <Play size={14} fill="currentColor" />}
                    </button>
                    <div className="texto-episodio">
                      <span className="titulo">
                        {f.numero !== null && <span className="numero-faixa">{f.numero}. </span>}
                        {f.titulo}
                      </span>
                      <span className="detalhe">
                        {[
                          f.artista && f.artista !== item.criador ? f.artista : null,
                          ativa && previa.carregando ? "Carregando…" : formatarDuracao(f.duracao_ms),
                          formatos,
                          baixavel?.tamanho ? mb(baixavel.tamanho) : null,
                        ]
                          .filter(Boolean)
                          .join(" · ")}
                      </span>
                      {ativa && (
                        <span className="progresso-episodio" aria-hidden="true">
                          <span style={{ width: `${previa.progresso(f.duracao_ms) * 100}%` }} />
                        </span>
                      )}
                      {nesta && progresso.total && (
                        <span className="progresso-episodio baixando" aria-hidden="true">
                          <span style={{ width: `${(progresso.feito / progresso.total) * 100}%` }} />
                        </span>
                      )}
                    </div>
                    {baixavel &&
                      (jaBaixada ? (
                        <span className="baixada-descobrir" title="Já está na biblioteca">
                          <Check size={16} aria-label="Na biblioteca" />
                        </span>
                      ) : (
                        <button
                          className="tocar-episodio"
                          disabled={baixando}
                          onClick={() => baixar([baixavel.nome])}
                          aria-label={`Baixar ${f.titulo}`}
                          title={`Baixar (${baixavel.extensao.toUpperCase()}${baixavel.tamanho ? `, ${mb(baixavel.tamanho)}` : ""})`}
                        >
                          <Download size={14} />
                        </button>
                      ))}
                  </li>
                );
              })}
            </ol>
          </div>
        </>
      )}
    </section>
  );
}
