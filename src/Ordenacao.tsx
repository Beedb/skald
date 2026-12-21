import { useMemo, useState } from "react";

export type Ordem<C extends string> = { campo: C; invertida: boolean };
export type Opcao<C extends string> = { campo: C; nome: string; natural: string; invertido: string };

export function Ordenacao<C extends string>({ campos, ordem, ordenar }: {
  campos: readonly Opcao<C>[];
  ordem: Ordem<C>;
  ordenar: (nova: Ordem<C>) => void;
}) {
  const atual = campos.find((c) => c.campo === ordem.campo) ?? campos[0];
  return (
    <div className="biblioteca-ordem">
      <label>
        Ordenar por
        <select value={ordem.campo} onChange={(e) => ordenar({ campo: e.target.value as C, invertida: false })}>
          {campos.map((c) => <option key={c.campo} value={c.campo}>{c.nome}</option>)}
        </select>
      </label>
      <button className="link" onClick={() => ordenar({ ...ordem, invertida: !ordem.invertida })} title="Inverter a ordem">
        {ordem.invertida ? atual.invertido : atual.natural}
      </button>
    </div>
  );
}

export type CampoColecao<T> = Opcao<string> & {
  valor: (item: T) => string | number | null;
  decrescente?: boolean;
};

const alfabeto = new Intl.Collator("pt-BR", { sensitivity: "base", numeric: true });

export function useOrdemColecao<T>(chave: string, campos: CampoColecao<T>[], itens: T[] | null) {
  const [ordem, definir] = useState<Ordem<string>>(() => {
    try {
      const salva = JSON.parse(localStorage.getItem(chave) ?? "null");
      if (campos.some((c) => c.campo === salva?.campo) && typeof salva.invertida === "boolean") return salva;
    } catch { /* armazenamento indisponível */ }
    return { campo: campos[0].campo, invertida: false };
  });
  const lista = useMemo(() => {
    const campo = campos.find((c) => c.campo === ordem.campo) ?? campos[0];
    const sentido = Boolean(campo.decrescente) !== ordem.invertida ? -1 : 1;
    return itens?.slice().sort((a, b) => {
      const x = campo.valor(a), y = campo.valor(b);
      if (x === null || y === null) return Number(x === null) - Number(y === null);
      return sentido * (typeof x === "number" && typeof y === "number" ? x - y : alfabeto.compare(String(x), String(y)));
    }) ?? null;
  }, [itens, campos, ordem]);
  function ordenar(nova: Ordem<string>) {
    definir(nova);
    try { localStorage.setItem(chave, JSON.stringify(nova)); } catch { /* vale nesta sessão */ }
  }
  return { lista, ordem, ordenar };
}
