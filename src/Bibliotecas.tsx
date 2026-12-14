import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { ChevronRight } from "lucide-react";
import Capa, { miniatura } from "./Capa";

type Resumo = { categoria: "music" | "podcast" | "audiobook"; itens: number; duracao_ms: number; capas: number[] };

const NOMES: Record<Resumo["categoria"], { titulo: string; um: string; varios: string; vazio: string }> = {
  music: { titulo: "Música", um: "música", varios: "músicas", vazio: "Nenhuma música ainda" },
  podcast: { titulo: "Podcasts", um: "programa", varios: "programas", vazio: "Nenhum programa ainda" },
  audiobook: { titulo: "Audiolivros", um: "livro", varios: "livros", vazio: "Nenhum livro ainda" },
};

/** "3 h 20 min", "45 min" ou "1.204 h" (bibliotecas grandes ficam só em horas). */
function horas(ms: number) {
  const min = Math.round(ms / 60000);
  if (min < 60) return `${min} min`;
  const h = Math.floor(min / 60);
  if (h >= 10) return `${h.toLocaleString("pt-BR")} h`;
  return min % 60 ? `${h} h ${min % 60} min` : `${h} h`;
}

/** Seletor de bibliotecas: cada uma numa prateleira, com as capas empilhadas como discos. */
export default function Bibliotecas({
  versao,
  onAbrir,
  onErro,
}: {
  versao: number;
  onAbrir: (categoria: Resumo["categoria"]) => void;
  onErro: (e: string) => void;
}) {
  const [resumos, setResumos] = useState<Resumo[] | null>(null);

  useEffect(() => {
    let valido = true;
    invoke<Resumo[]>("library_overview")
      // Só capas que existem (música sem capa viraria um quadrado vazio na pilha), até 5.
      .then((lista) =>
        Promise.all(
          lista.map(async (r) => {
            const urls = await Promise.all(r.capas.map(miniatura));
            return { ...r, capas: r.capas.filter((_, i) => urls[i]).slice(0, 5) };
          }),
        ),
      )
      .then((lista) => valido && setResumos(lista))
      .catch((e) => onErro(String(e)));
    return () => {
      valido = false;
    };
  }, [versao]);

  return (
    <div className="bibliotecas colecao-rolagem">
      <h1>Biblioteca</h1>
      <ul className="prateleiras">
        {(resumos ?? []).map((r) => {
          const n = NOMES[r.categoria];
          return (
            <li key={r.categoria}>
              <button className="prateleira" onClick={() => onAbrir(r.categoria)}>
                <span className="prateleira-capas" aria-hidden="true">
                  {r.capas.length ? r.capas.map((id) => <Capa key={id} id={id} />) : <Capa id={null} />}
                </span>
                <span className="prateleira-texto">
                  <strong>{n.titulo}</strong>
                  <span>
                    {r.itens === 0
                      ? n.vazio
                      : `${r.itens.toLocaleString("pt-BR")} ${r.itens === 1 ? n.um : n.varios}` +
                        (r.duracao_ms > 0 ? ` · ${horas(r.duracao_ms)}` : "")}
                  </span>
                </span>
                <ChevronRight size={20} className="prateleira-seta" aria-hidden="true" />
              </button>
            </li>
          );
        })}
      </ul>
      {resumos && <p className="bibliotecas-nota">Outros áudios ainda não estão disponíveis.</p>}
    </div>
  );
}
