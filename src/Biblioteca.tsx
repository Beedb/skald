import { noAndroid } from "./android";
import { useEffect, useLayoutEffect, useRef, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { useMenuMusica } from "./MenuMusica";
import { useVirtualizer } from "@tanstack/react-virtual";
import { ArrowDown, ArrowUp } from "lucide-react";

export type MediaRow = {
  id: number;
  title: string | null;
  artist: string | null;
  album: string | null;
  duration_ms: number | null;
  missing: boolean;
};

type Campo = "artista" | "titulo" | "album" | "adicionada" | "duracao" | "ano" | "escutas";
type Ordem = { campo: Campo; invertida: boolean };

/** Campos de ordenação; `natural` é o sentido sem inverter (as listas de A a Z sobem). */
const CAMPOS: { campo: Campo; nome: string; natural: string; invertido: string }[] = [
  { campo: "artista", nome: "Artista", natural: "A a Z", invertido: "Z a A" },
  { campo: "titulo", nome: "Título", natural: "A a Z", invertido: "Z a A" },
  { campo: "album", nome: "Álbum", natural: "A a Z", invertido: "Z a A" },
  { campo: "adicionada", nome: "Adicionadas", natural: "mais recentes primeiro", invertido: "mais antigas primeiro" },
  { campo: "duracao", nome: "Duração", natural: "mais curtas primeiro", invertido: "mais longas primeiro" },
  { campo: "ano", nome: "Ano", natural: "mais novas primeiro", invertido: "mais antigas primeiro" },
  { campo: "escutas", nome: "Mais tocadas", natural: "mais tocadas primeiro", invertido: "menos tocadas primeiro" },
];

const PAGINA = 500;
const ALTURA_LINHA = 36;

export function formatarDuracao(ms: number | null) {
  if (!ms) return "";
  const s = Math.round(ms / 1000);
  const h = Math.floor(s / 3600);
  const m = Math.floor((s % 3600) / 60);
  const ss = String(s % 60).padStart(2, "0");
  return h > 0 ? `${h}:${String(m).padStart(2, "0")}:${ss}` : `${m}:${ss}`;
}

type Props = {
  total: number;
  /** Muda quando a biblioteca é alterada (ex.: após importar), descartando o cache. */
  versao: number;
  /** Texto da busca (vazio: biblioteca toda). Mudar a busca recarrega a lista e volta ao topo. */
  busca: string;
  tocandoId: number | null;
  onTocar: (id: number) => void;
  curtidas: Set<number>;
  onCurtir: (mediaId: number) => void;
  /** Falso enquanto o player completo ocupa a tela; a lista fica montada e guarda a rolagem. */
  visivel: boolean;
};

export function BotaoCurtir({ curtida, onClick }: { curtida: boolean; onClick: () => void }) {
  return (
    <button
      className={"curtir" + (curtida ? " curtida" : "")}
      onClick={(e) => {
        // Curtir não seleciona nem toca a linha.
        e.stopPropagation();
        onClick();
      }}
      onDoubleClick={(e) => e.stopPropagation()}
      aria-pressed={curtida}
      aria-label={curtida ? "Descurtir" : "Curtir"}
      title={curtida ? "Remover de Curtidas" : "Adicionar a Curtidas"}
    >
      {curtida ? "♥" : "♡"}
    </button>
  );
}

/** Sentido na tela: as de texto e duração sobem sem inverter; data, ano e escutas descem. */
function seta(o: Ordem): "sobe" | "desce" {
  const crescente = ["artista", "titulo", "album", "duracao"].includes(o.campo);
  return crescente !== o.invertida ? "sobe" : "desce";
}

export default function Biblioteca({
  total,
  versao,
  busca,
  tocandoId,
  onTocar,
  curtidas,
  onCurtir,
  visivel,
}: Props) {
  const scrollRef = useRef<HTMLDivElement>(null);
  const rolagem = useRef(0);

  // Ao voltar do player completo, a lista reaparece na mesma posição.
  useLayoutEffect(() => {
    if (visivel && scrollRef.current) scrollRef.current.scrollTop = rolagem.current;
  }, [visivel]);
  const paginas = useRef(new Map<number, MediaRow[]>());
  const pedidas = useRef(new Set<number>());
  const [ordem, setOrdem] = useState<Ordem>({ campo: "artista", invertida: false });
  const filtro = `${busca}\u0000${ordem.campo}\u0000${ordem.invertida}`;
  const chave = `${versao}\u0000${filtro}`;
  const versaoAtual = useRef(chave);
  const filtroAnterior = useRef(filtro);

  useEffect(() => {
    invoke<Ordem>("library_sort")
      .then(setOrdem)
      .catch(() => {});
  }, []);

  function ordenar(nova: Ordem) {
    invoke("set_library_sort", { ordem: nova })
      .then(() => setOrdem(nova))
      .catch(() => {});
  }

  /** Clique no título da coluna: ordena por ela; de novo, inverte. */
  const porColuna = (campo: Campo) =>
    ordenar(ordem.campo === campo ? { campo, invertida: !ordem.invertida } : { campo, invertida: false });
  const [, setTick] = useState(0);
  const abrirMenu = useMenuMusica();
  // Seleção múltipla: clique, Ctrl+clique (alterna) e Shift+clique (intervalo).
  const [selecao, setSelecao] = useState<Set<number>>(new Set());
  const ancora = useRef<number | null>(null);

  useEffect(() => {
    if (selecao.size === 0) return;
    const tecla = (e: KeyboardEvent) => e.key === "Escape" && setSelecao(new Set());
    window.addEventListener("keydown", tecla);
    return () => window.removeEventListener("keydown", tecla);
  }, [selecao]);

  function clicar(e: React.MouseEvent, indice: number, id: number) {
    if (e.shiftKey && ancora.current !== null) {
      const de = ancora.current;
      invoke<number[]>("media_ids_range", { busca, de, ate: indice })
        .then((ids) => setSelecao(new Set(ids)))
        .catch(() => {});
      return;
    }
    ancora.current = indice;
    if (e.ctrlKey || e.metaKey) {
      const s = new Set(selecao);
      if (s.has(id)) s.delete(id);
      else s.add(id);
      setSelecao(s);
    } else {
      setSelecao(new Set([id]));
    }
  }

  function menu(e: React.MouseEvent, indice: number, id: number) {
    let atual = selecao;
    if (!selecao.has(id)) {
      atual = new Set([id]);
      setSelecao(atual);
      ancora.current = indice;
    }
    abrirMenu(e, id, { tocar: () => onTocar(id), selecao: [...atual] });
  }

  const virtualizer = useVirtualizer({
    count: total,
    getScrollElement: () => scrollRef.current,
    estimateSize: () => ALTURA_LINHA,
    overscan: 20,
  });

  useEffect(() => {
    versaoAtual.current = chave;
    if (filtroAnterior.current !== filtro) {
      filtroAnterior.current = filtro;
      rolagem.current = 0;
      if (scrollRef.current) scrollRef.current.scrollTop = 0;
    }
    paginas.current.clear();
    pedidas.current.clear();
    setSelecao(new Set());
    ancora.current = null;
    setTick((t) => t + 1);
  }, [chave]);

  const itens = virtualizer.getVirtualItems();
  const primeira = itens.length ? Math.floor(itens[0].index / PAGINA) : 0;
  const ultima = itens.length ? Math.floor(itens[itens.length - 1].index / PAGINA) : 0;

  // Busca só as páginas que estão (ou estão quase) na tela.
  useEffect(() => {
    for (let p = primeira; p <= ultima; p++) {
      if (pedidas.current.has(p)) continue;
      pedidas.current.add(p);
      const versaoPedida = chave;
      invoke<MediaRow[]>("list_media", { offset: p * PAGINA, limit: PAGINA, busca })
        .then((linhas) => {
          if (versaoPedida !== versaoAtual.current) return;
          paginas.current.set(p, linhas);
          setTick((t) => t + 1);
        })
        .catch(() => pedidas.current.delete(p));
    }
  }, [primeira, ultima, chave]);

  const atual = CAMPOS.find((c) => c.campo === ordem.campo) ?? CAMPOS[0];

  if (total === 0) {
    return (
      <p className="vazio">
        {busca
          ? `Nenhuma música encontrada para “${busca}”.`
          : 'Nenhuma música na biblioteca. Use "Importar pasta" para começar.'}
      </p>
    );
  }

  return (
    <div className="biblioteca">
      <div className="biblioteca-ordem">
        <label>
          Ordenar por
          <select
            value={ordem.campo}
            onChange={(e) => ordenar({ campo: e.target.value as Campo, invertida: false })}
          >
            {CAMPOS.map((c) => (
              <option key={c.campo} value={c.campo}>
                {c.nome}
              </option>
            ))}
          </select>
        </label>
        <button
          className="link"
          onClick={() => ordenar({ ...ordem, invertida: !ordem.invertida })}
          title="Inverter a ordem"
        >
          {ordem.invertida ? atual.invertido : atual.natural}
        </button>
      </div>
      <div className="linha cabecalho" role="row">
        <span />
        {(
          [
            ["titulo", "Título", ""],
            ["artista", "Artista", ""],
            ["album", "Álbum", ""],
            ["duracao", "Duração", " duracao"],
          ] as [Campo, string, string][]
        ).map(([campo, nome, classe]) => (
          <button
            key={campo}
            className={"coluna-ordem" + classe + (ordem.campo === campo ? " ativa" : "")}
            onClick={() => porColuna(campo)}
            aria-sort={ordem.campo === campo ? (seta(ordem) === "sobe" ? "ascending" : "descending") : undefined}
          >
            {nome}
            {ordem.campo === campo &&
              (seta(ordem) === "sobe" ? <ArrowUp size={13} aria-hidden="true" /> : <ArrowDown size={13} aria-hidden="true" />)}
          </button>
        ))}
      </div>
      <div
        ref={scrollRef}
        className="lista"
        role="table"
        onScroll={(e) => {
          if (visivel) rolagem.current = e.currentTarget.scrollTop;
        }}
      >
        <div style={{ height: virtualizer.getTotalSize(), position: "relative" }}>
          {itens.map((item) => {
            const m = paginas.current.get(Math.floor(item.index / PAGINA))?.[item.index % PAGINA];
            return (
              <div
                key={item.key}
                role="row"
                className={
                  "linha" +
                  (m?.missing ? " ausente" : "") +
                  (m && m.id === tocandoId ? " atual" : "") +
                  (m && selecao.has(m.id) ? " selecionada" : "")
                }
                aria-selected={m ? selecao.has(m.id) : undefined}
                onClick={(e) => {
                  if (!m) return;
                  // Android: um toque toca; com seleção já aberta (toque longo → menu), o toque seleciona.
                  if (noAndroid && selecao.size === 0 && !e.ctrlKey && !e.shiftKey) onTocar(m.id);
                  else clicar(e, item.index, m.id);
                }}
                onDoubleClick={() => !noAndroid && m && onTocar(m.id)}
                onContextMenu={(e) => m && menu(e, item.index, m.id)}
                title={m?.missing ? "Arquivo não encontrado" : undefined}
                style={{ height: ALTURA_LINHA, transform: `translateY(${item.start}px)` }}
              >
                {m ? (
                  <>
                    <BotaoCurtir curtida={curtidas.has(m.id)} onClick={() => onCurtir(m.id)} />
                    <span>{m.title ?? "Sem título"}</span>
                    <span>{m.artist ?? "Artista desconhecido"}</span>
                    <span>{m.album ?? ""}</span>
                    <span className="duracao">{formatarDuracao(m.duration_ms)}</span>
                  </>
                ) : (
                  <span className="carregando">…</span>
                )}
              </div>
            );
          })}
        </div>
      </div>
    </div>
  );
}
