import { useEffect, useState } from 'react'
import { api } from '../api'
import type { ClubListItem } from '../bindings/ClubListItem'
import type { CompetitionListItem } from '../bindings/CompetitionListItem'
import type { NationOption } from '../bindings/NationOption'
import type { ScoutFind } from '../bindings/ScoutFind'
import type { ScoutList } from '../bindings/ScoutList'
import { money } from '../format'
import { useNav } from '../nav'
import { NO_SCOUT_FILTER, SCOUT_FILTER_OPTIONS, scoutChange, scoutChecked, scoutPasses } from '../scoutFilter'
import { DialogFrame, Overlay } from './Dialog'
import ListFileButtons from './ListFileButtons'
import { ErrorBox, Link, PanelTitle, PurpleMenu } from './Screen'

// Aba "Olheiro #N" da Pesquisa Jogador & Staff: a tarefa do olheiro ("Designar Olheiro") e os
// jogadores que ele já observou, com a recomendação em estrelas. As regras ficam no core.

type Kind = 'club' | 'opponent' | 'youth' | 'nation' | 'region' | 'competition'
const TASKS: { key: Kind; label: string }[] = [
  { key: 'club', label: 'Clube' },
  { key: 'opponent', label: 'Próximo Adversário' },
  { key: 'youth', label: 'Jogadores Jovens' },
  { key: 'nation', label: 'País' },
  { key: 'region', label: 'Região' },
  { key: 'competition', label: 'Competição' },
]
const REGIONS = [
  { id: 5, name: 'América do Sul' },
  { id: 2, name: 'Europa' },
  { id: 3, name: 'América do Norte' },
  { id: 0, name: 'África' },
  { id: 1, name: 'Ásia' },
  { id: 4, name: 'Oceânia' },
]

// Ordenar pelas colunas, como na Pesquisa: cada uma na sua direção (estrelas e valor do maior
// para o menor, a idade dos mais novos, o resto por ordem alfabética ou do campo)
type SortKey = 'rec' | 'name' | 'club' | 'base' | 'position' | 'age' | 'value'
const COLUMNS: { label: string; key?: SortKey; left?: boolean }[] = [
  { label: 'Rec', key: 'rec' },
  { label: 'Inf' },
  { label: 'Nome', key: 'name', left: true },
  { label: 'Clube', key: 'club', left: true },
  { label: 'Base', key: 'base', left: true },
  { label: 'Posição', key: 'position', left: true },
  { label: 'Idade', key: 'age' },
  { label: 'Valor', key: 'value' },
]
const text = (a: string | null | undefined, b: string | null | undefined) =>
  (a ?? '￿').localeCompare(b ?? '￿', 'pt-BR', { sensitivity: 'base' })
const ORDER: Record<SortKey, (a: ScoutFind, b: ScoutFind) => number> = {
  rec: (a, b) => b.stars - a.stars,
  name: (a, b) => text(a.listName, b.listName),
  club: (a, b) => text(a.club?.shortName, b.club?.shortName),
  base: (a, b) => text(a.base, b.base),
  position: (a, b) => a.positionRank - b.positionRank,
  age: (a, b) => a.age - b.age,
  value: (a, b) => (b.value ?? -1) - (a.value ?? -1),
}

/** Escolher o alvo de uma tarefa: um clube ou uma competição (pelo nome), um país ou uma região. */
function TargetDialog({
  kind,
  nations,
  onCancel,
  onPick,
}: {
  kind: Kind
  nations: NationOption[]
  onCancel: () => void
  onPick: (id: number) => void
}) {
  const [text, setText] = useState('')
  const [clubs, setClubs] = useState<ClubListItem[]>([])
  const [comps, setComps] = useState<CompetitionListItem[]>([])
  useEffect(() => {
    if (kind === 'competition') api.listCompetitions().then(setComps, () => setComps([]))
  }, [kind])
  useEffect(() => {
    if (kind !== 'club') return
    const t = setTimeout(() => {
      api.searchClubs(text).then(setClubs, () => setClubs([]))
    }, 150)
    return () => clearTimeout(t)
  }, [kind, text])
  const items: { id: number; label: string; detail?: string }[] =
    kind === 'club'
      ? clubs.map((c) => ({ id: c.club.id, label: c.club.name, detail: [c.division, c.nation].filter(Boolean).join(' · ') }))
      : kind === 'competition'
        ? comps
            .filter((c) => c.name.toLowerCase().includes(text.trim().toLowerCase()))
            .sort((a, b) => b.reputation - a.reputation)
            .map((c) => ({ id: c.id, label: c.name, detail: c.nation ?? (c.kind === 'national' ? 'Seleções' : undefined) }))
        : kind === 'nation'
          ? nations.map((n) => ({ id: n.id, label: n.name }))
          : REGIONS.map((r) => ({ id: r.id, label: r.name }))
  const title =
    kind === 'club'
      ? 'Observar Clube'
      : kind === 'competition'
        ? 'Observar Competição'
        : kind === 'nation'
          ? 'Observar País'
          : 'Observar Região'
  return (
    <Overlay>
      <DialogFrame title={title} width={520} onCancel={onCancel}>
        {(kind === 'club' || kind === 'competition') && (
          <input
            autoFocus
            value={text}
            onChange={(e) => setText(e.target.value)}
            placeholder={kind === 'club' ? 'Nome do clube' : 'Nome da competição'}
            className="mb-2 h-7 w-full border border-[#1d3a1f] bg-black px-2 text-[15px] text-cm-yellow outline-none"
          />
        )}
        <div className="max-h-[360px] overflow-auto">
          {items.map((i) => (
            <button
              key={i.id}
              onClick={() => onPick(i.id)}
              className="flex w-full items-center justify-between px-2 py-0.5 text-left hover:bg-cm-sel"
            >
              <span className="font-title text-[17px] text-white">{i.label}</span>
              {i.detail && <span className="text-cm-yellow">{i.detail}</span>}
            </button>
          ))}
        </div>
      </DialogFrame>
    </Overlay>
  )
}

export default function ScoutPanel({ slot, nations }: { slot: number; nations: NationOption[] }) {
  const nav = useNav()
  const [list, setList] = useState<ScoutList | null>(null)
  const [picking, setPicking] = useState<Kind | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [notice, setNotice] = useState<string | null>(null)
  const [filter, setFilter] = useState(NO_SCOUT_FILTER)
  const [sort, setSort] = useState<SortKey>('rec')

  const reload = () =>
    api.scoutList(slot).then(
      (l) => {
        setList(l)
        setError(null)
      },
      (e) => setError(String(e)),
    )
  useEffect(() => {
    void reload()
    setFilter(NO_SCOUT_FILTER)
    setNotice(null)
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [slot])

  const run = async (p: Promise<ScoutList>) => {
    try {
      setList(await p)
      setError(null)
    } catch (e) {
      setError(String(e))
    }
  }
  const assign = (kind: Kind) => {
    if (kind === 'opponent' || kind === 'youth') void run(api.assignScout(slot, kind, null))
    else setPicking(kind)
  }
  const noScout = !!list && !list.scout
  // Empates: a ordem do olheiro (estrelas e qualidade), que é a da lista
  const shown = (list?.finds.filter((f) => scoutPasses(f, filter)) ?? []).sort(ORDER[sort])
  const filtered = filter.line || filter.side || filter.stars

  return (
    <>
      <div className="mx-2 mt-2 flex shrink-0 items-center gap-1.5 rounded-md bg-cm-headdeep px-2 py-1.5">
        <PurpleMenu label="Designar Olheiro" options={TASKS} disabled={noScout} onChange={assign} />
        <div className="flex-1" />
        <ListFileButtons
          slot={slot}
          disabled={noScout}
          onLoaded={() => void reload()}
          onMessage={(text, bad) => (bad ? (setError(text), setNotice(null)) : (setNotice(text), setError(null)))}
        />
        <PurpleMenu
          label={filtered ? 'Filtrar ✓' : 'Filtrar'}
          options={SCOUT_FILTER_OPTIONS}
          checked={(k) => scoutChecked(filter, k)}
          onChange={(k) => setFilter((f) => scoutChange(f, k))}
          align="right"
        />
        <button className="cm-purple h-6 w-40" disabled={noScout || !list?.task} onClick={() => void run(api.clearScout(slot))}>
          Apagar
        </button>
      </div>
      <div className="mx-2 mt-2 flex min-h-0 flex-1 flex-col rounded-md bg-cm-surface">
        <PanelTitle
          title={`Olheiro #${slot}`}
          right={
            <span className="truncate text-[12px] text-cm-magenta">
              {noScout
                ? 'O clube não tem um olheiro para esta aba.'
                : (list?.task ?? `${list?.scout ?? 'O olheiro'} está sem tarefa: use Designar Olheiro.`)}
            </span>
          }
        />
        <ErrorBox>{error}</ErrorBox>
        {notice && <div className="px-3 py-1 font-semibold text-cm-mint">{notice}</div>}
        <div className="min-h-0 flex-1 overflow-auto">
          <table className="w-full table-fixed border-collapse">
            <colgroup>
              <col className="w-20" />
              <col className="w-12" />
              <col />
              <col className="w-[18%]" />
              <col className="w-[16%]" />
              <col className="w-[13%]" />
              <col className="w-14" />
              <col className="w-24" />
            </colgroup>
            <thead className="sticky top-0 z-10">
              <tr className="h-6">
                {COLUMNS.map((c) => (
                  <th
                    key={c.label}
                    onClick={c.key ? () => setSort(c.key!) : undefined}
                    className={`bg-cm-headdeep px-2 font-mono text-[11px] font-bold uppercase tracking-[0.1em] ${c.left ? 'text-left' : ''} ${
                      c.key ? 'cursor-pointer hover:text-white' : ''
                    } ${c.key === sort ? 'text-cm-yellow' : 'text-cm-dim'}`}
                  >
                    {c.label}
                    {c.key === sort && ' ▾'}
                  </th>
                ))}
              </tr>
            </thead>
            <tbody>
              {shown.map((f) => (
                <tr key={f.id} data-person={f.id} className="h-6 text-[14px]">
                  <td className="px-2 text-center text-cm-yellow">{'*'.repeat(f.stars)}</td>
                  <td className="px-1 text-center">
                    {f.injured ? (
                      <span className="bg-[#b8560c] px-0.5 font-bold text-white">Les</span>
                    ) : (
                      f.wanted && (
                        <span
                          className="border border-gray-700 bg-gray-900 px-0.5 font-bold text-cm-yellow"
                          title="Desejado: outro clube quer o jogador"
                        >
                          Des
                        </span>
                      )
                    )}
                  </td>
                  <td className="truncate px-2 text-white">
                    <Link onClick={() => nav.go({ kind: 'person', id: f.id })}>{f.listName}</Link>
                  </td>
                  <td className="truncate px-2 text-cm-magenta">
                    {f.club ? <Link onClick={() => nav.go({ kind: 'club', id: f.club!.id })}>{f.club.shortName}</Link> : 'Sem clube'}
                  </td>
                  <td className="truncate px-2 text-cm-yellow">{f.base ?? '-'}</td>
                  <td className="truncate px-2 text-cm-orange">{f.position}</td>
                  <td className="px-2 text-center tabular-nums text-white">{f.age}</td>
                  <td className="px-2 text-right tabular-nums text-white">{f.value === null ? '-' : money(f.value)}</td>
                </tr>
              ))}
            </tbody>
          </table>
        </div>
        <div className="shrink-0 border-t border-cm-line px-3 py-1.5 text-right font-mono text-[12px] uppercase tracking-wider text-cm-magenta">
          {shown.length.toLocaleString('pt-BR')} jogadores encontrados
          {filtered ? ` (${((list?.finds.length ?? 0) - shown.length).toLocaleString('pt-BR')} filtrados)` : ''}
        </div>
      </div>
      {picking && (
        <TargetDialog
          kind={picking}
          nations={nations}
          onCancel={() => setPicking(null)}
          onPick={(id) => {
            setPicking(null)
            void run(api.assignScout(slot, picking, id))
          }}
        />
      )}
    </>
  )
}
