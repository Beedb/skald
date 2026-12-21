import { useEffect, useState } from "react";
import { invoke } from "@tauri-apps/api/core";
import { Play } from "lucide-react";
import Capa from "./Capa";
import { GradeColecao } from "./Colecao";
import type { PlaylistResumo } from "./Lateral";

export function CartaoPlaylist({ p, onAbrir, onTocar }: { p: PlaylistResumo; onAbrir: () => void; onTocar: () => void }) {
  const [capaEscolhida, setCapaEscolhida] = useState<string | null>(null);
  useEffect(() => {
    if (!p.capa_escolhida) return setCapaEscolhida(null);
    let valido = true;
    invoke<string | null>("playlist_cover", { id: p.id })
      .then((c) => valido && setCapaEscolhida(c))
      .catch(() => {});
    return () => {
      valido = false;
    };
  }, [p.id, p.capa_escolhida]);

  return (
    <div className="cartao-playlist">
      <button className="abrir" onClick={onAbrir} title={p.name}>
        {capaEscolhida ? (
          <div className="capa-colecao">
            <img src={capaEscolhida} alt="" draggable={false} />
          </div>
        ) : (
          <Capa id={p.primeira_media_id} />
        )}
        <span className="nome">
          {p.kind === "curtidas" ? "♥ " : ""}
          {p.name}
        </span>
        <span className="detalhe">
          {p.total} {p.total === 1 ? "música" : "músicas"}
        </span>
      </button>
      <button className="tocar-cartao" onClick={onTocar} disabled={!p.total} aria-label={`Tocar ${p.name}`}>
        <Play size={16} fill="currentColor" />
      </button>
    </div>
  );
}

export default function Playlists({ playlists, onAbrir, onErro }: {
  playlists: PlaylistResumo[];
  onAbrir: (id: number) => void;
  onErro: (mensagem: string) => void;
}) {
  return (
    <section className="colecao">
      <h2>Playlists</h2>
      <GradeColecao itens={playlists} cartao={(p) => (
        <CartaoPlaylist key={p.id} p={p} onAbrir={() => onAbrir(p.id)}
          onTocar={() => invoke("play_playlist", { id: p.id, ordem: "personalizada", indice: 0 }).catch(e => onErro(String(e)))} />
      )} />
    </section>
  );
}
