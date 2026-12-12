import Fila, { type VisaoFila } from "./Fila";
import { Capa, Controles, Progresso, SeletorVelocidade, Volume, type Reproducao } from "./PlayerBar";
import { useState } from "react";
import { ArrowLeft, Ellipsis, PanelRightClose, PanelRightOpen } from "lucide-react";
import { BotaoCurtir } from "./Biblioteca";
import Letra from "./Letra";
import Relacionados from "./Relacionados";
import { useMenuMusica } from "./MenuMusica";

export type Detalhes = {
  id: number;
  album_artist: string | null;
  genre: string | null;
  year: number | null;
  track_number: number | null;
  disc_number: number | null;
  path: string;
  file_size: number | null;
  formato: string | null;
  bitrate_kbps: number | null;
  sample_rate: number | null;
  bit_depth: number | null;
  canais: number | null;
  capa: string | null;
  /** Baixada pelo Descobrir (acervo::Origem). */
  origem: { fonte: string; item: string; pagina_url: string | null; licenca_nome: string; licenca_url: string | null } | null;
};

function tamanho(bytes: number) {
  return bytes >= 1024 * 1024 ? `${(bytes / 1024 / 1024).toFixed(1)} MB` : `${Math.round(bytes / 1024)} KB`;
}

function canais(n: number) {
  return n === 1 ? "mono" : n === 2 ? "estéreo" : `${n} canais`;
}

/** Linhas de "Informações": só as que existem. */
function informacoes(d: Detalhes): [string, string][] {
  const qualidade = [
    d.formato,
    d.bitrate_kbps && `${d.bitrate_kbps} kbps`,
    d.sample_rate && `${(d.sample_rate / 1000).toLocaleString("pt-BR")} kHz`,
    d.bit_depth && `${d.bit_depth} bits`,
    d.canais && canais(d.canais),
  ].filter(Boolean);
  const linhas: [string, string | null | false | undefined][] = [
    ["Artista do álbum", d.album_artist],
    ["Gênero", d.genre],
    ["Ano", d.year?.toString()],
    ["Faixa", d.track_number ? `${d.track_number}${d.disc_number ? ` (disco ${d.disc_number})` : ""}` : null],
    ["Qualidade", qualidade.length > 0 && qualidade.join(" · ")],
    ["Tamanho", d.file_size ? tamanho(d.file_size) : null],
    ["Arquivo", d.path],
    ["Origem", d.origem && (d.origem.fonte === "internet_archive" ? `Internet Archive (${d.origem.item})` : d.origem.item)],
    ["Licença", d.origem?.licenca_nome],
  ];
  return linhas.filter((l): l is [string, string] => Boolean(l[1]));
}

type Props = {
  r: Reproducao;
  fila: VisaoFila | null;
  detalhes: Detalhes | null;
  onVoltar: () => void;
};

type Aba = "fila" | "letra" | "relacionados" | "sobre";
const ABAS: [Aba, string][] = [
  ["fila", "Fila"],
  ["letra", "Letra"],
  ["relacionados", "Relacionados"],
  ["sobre", "Sobre"],
];

const CHAVE_PAINEL = "skald-player-painel-oculto";

export default function PlayerCompleto({ r, fila, detalhes, onVoltar }: Props) {
  const m = r.musica;
  const [aba, setAba] = useState<Aba>("fila");
  // Painel de detalhes (fila, letra…) escondido: capa e controles vão para o centro. Lembrado nesta tela.
  const [oculto, setOculto] = useState(() => {
    try {
      return localStorage.getItem(CHAVE_PAINEL) === "1";
    } catch {
      return false;
    }
  });
  function alternarPainel() {
    const novo = !oculto;
    setOculto(novo);
    try {
      localStorage.setItem(CHAVE_PAINEL, novo ? "1" : "0");
    } catch {
      /* sem armazenamento local: vale só nesta sessão */
    }
  }
  const abrirMenu = useMenuMusica();
  const info = detalhes && detalhes.id === m?.id ? informacoes(detalhes) : [];
  return (
    <section className={"player-completo" + (oculto ? " sem-painel" : "")} aria-label="Player completo">
      {r.capa && <div className="pc-fundo" style={{ backgroundImage: `url("${r.capa}")` }} aria-hidden="true" />}
      <div className="pc-barra">
        <button className="icone-botao" onClick={onVoltar} aria-label="Voltar" title="Voltar">
          <ArrowLeft size={22} />
        </button>
        <button
          className="icone-botao"
          onClick={alternarPainel}
          aria-pressed={!oculto}
          aria-label={oculto ? "Mostrar fila e detalhes" : "Ocultar fila e detalhes"}
          title={oculto ? "Mostrar fila e detalhes" : "Ocultar fila e detalhes"}
        >
          {oculto ? <PanelRightOpen size={22} /> : <PanelRightClose size={22} />}
        </button>
      </div>

      <div className="pc-corpo">
        <div className="pc-principal">
          <div className="pc-topo">
            <Capa src={r.capa} className="capa-grande" />
            <div className="pc-titulos">
              <h1>{m ? (m.title ?? "Sem título") : "Nada tocando"}</h1>
              {m && <p className="pc-artista">{m.artist ?? "Artista desconhecido"}</p>}
              {m?.album && <p className="pc-album">{m.album}</p>}
              {m && (
                <div className="pc-acoes">
                  <BotaoCurtir curtida={r.curtida} onClick={r.onCurtir} />
                  <button
                    className="icone-botao"
                    onClick={(e) => abrirMenu(e, m.id)}
                    aria-label="Mais opções"
                    title="Mais opções"
                  >
                    <Ellipsis size={20} />
                  </button>
                </div>
              )}
            </div>
          </div>
          <div className="pc-base">
            <Progresso r={r} />
            <div className="pc-controles">
              {r.podcast ? <SeletorVelocidade r={r} /> : <span />}
              <Controles r={r} grande />
              <Volume r={r} />
            </div>
          </div>
        </div>

        <div className="pc-lateral" hidden={oculto}>
          <div className="abas" role="tablist">
            {ABAS.map(([id, rotulo]) => (
              <button
                key={id}
                role="tab"
                aria-selected={aba === id}
                className={aba === id ? "ativa" : ""}
                onClick={() => setAba(id)}
              >
                {rotulo}
              </button>
            ))}
          </div>
          <div className="pc-aba">
            {aba === "fila" && <Fila fila={fila} onErro={r.onErro} titulo="Fila de reprodução" />}
            {aba === "letra" && <Letra id={m?.id ?? null} posicaoMs={r.estado?.posicao_ms ?? 0} onErro={r.onErro} />}
            {aba === "relacionados" && <Relacionados id={m?.id ?? null} onErro={r.onErro} />}
            {aba === "sobre" &&
              (info.length > 0 ? (
                <section className="pc-info">
                  <h3>Sobre esta música</h3>
                  <dl>
                    {info.map(([rotulo, valor]) => (
                      <div key={rotulo}>
                        <dt>{rotulo}</dt>
                        <dd>{valor}</dd>
                      </div>
                    ))}
                  </dl>
                </section>
              ) : (
                <p className="dica">Nada tocando.</p>
              ))}
          </div>
        </div>
      </div>
    </section>
  );
}
