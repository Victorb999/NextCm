import { useState } from 'react'
import { api } from '../../api'
import type { ClubRef } from '../../bindings/ClubRef'
import type { CompetitionProfile } from '../../bindings/CompetitionProfile'
import type { RecordCategory } from '../../bindings/RecordCategory'
import type { RecordEntry } from '../../bindings/RecordEntry'
import { Empty, ErrorBox, Link, Panel, PurpleMenu, Tabs } from '../../components/Screen'
import { useNav, useScreenState } from '../../nav'
import { useLoad } from '../../useLoad'

// A aba Histórico da competição, como o Histórico do CM: os Vencedores, os Registros (os de
// sempre ou os da temporada em curso) e o recordista de cada temporada em Público, Resultados,
// Sequências, Equipes e Jogadores, escolhido no Ver. As contas são do core.

const TABS = [
  { key: 'winners', label: 'Vencedores' },
  { key: 'records', label: 'Registros' },
  { key: 'crowd', label: 'Público' },
  { key: 'results', label: 'Resultados' },
  { key: 'streaks', label: 'Sequências' },
  { key: 'teams', label: 'Equipes' },
  { key: 'players', label: 'Jogadores' },
]

const TH = 'bg-cm-headdeep px-2 text-[11px] font-bold uppercase tracking-[0.1em] text-cm-yellow'

function ClubLink({ club }: { club: ClubRef | null }) {
  const nav = useNav()
  if (!club) return <span className="text-cm-dim">-</span>
  return (
    <Link onClick={() => nav.go({ kind: 'club', id: club.id })} className="text-cm-magenta">
      {club.shortName}
    </Link>
  )
}

function Winners({ c }: { c: CompetitionProfile }) {
  if (c.history.length === 0) return <Empty>Sem histórico registrado.</Empty>
  const head = ['Ano', 'Campeão', 'Vice', '3º']
  return (
    <Panel title="Vencedores" className="flex-1">
      <div className="min-h-0 flex-1 overflow-auto">
        <table className="w-full border-collapse">
          <thead className="sticky top-0 z-10">
            <tr className="h-8">
              {head.map((h) => (
                <th key={h} className={`${TH} text-left`}>
                  {h}
                </th>
              ))}
            </tr>
          </thead>
          <tbody>
            {c.history.map((h, i) => (
              <tr key={i} className="h-[30px] text-[14.5px]">
                <td className="w-20 px-2 font-semibold tabular-nums text-cm-yellow">{h.year ?? '-'}</td>
                <td className="px-2">
                  <ClubLink club={h.winner} />
                </td>
                <td className="px-2">
                  <ClubLink club={h.runnerUp} />
                </td>
                <td className="px-2">
                  <ClubLink club={h.third} />
                </td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
    </Panel>
  )
}

/** O texto de um recorde, que abre a ficha do jogador (ou do clube). */
export function RecordText({ r, season }: { r: RecordEntry; season?: boolean }) {
  const nav = useNav()
  const text = season && r.season ? `${r.text} ${r.season}` : r.text
  const open =
    r.person !== null
      ? () => nav.go({ kind: 'person', id: r.person! })
      : r.club !== null
        ? () => nav.go({ kind: 'club', id: r.club! })
        : null
  return <span className="truncate font-semibold text-cm-yellow">{open ? <Link onClick={open}>{text}</Link> : text}</span>
}

const REGISTERED_PLAYERS = ['top_scorer', 'haul', 'assists']

const VIEWS = [
  { key: 'all', label: 'Todos os Tempos' },
  { key: 'current', label: 'Atual' },
]

export default function HistoryPanel({ c }: { c: CompetitionProfile }) {
  const [tab, setTab] = useScreenState('historyTab', 'winners')
  const [views, setViews] = useScreenState<Record<string, string>>('historyView', {})
  const [records, setRecords] = useState<RecordCategory[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  useLoad(() => api.competitionRecords(c.id), [c.id], setRecords, setError)

  const cats = (records ?? []).filter((r) => r.group === tab)
  // Registros: o Ver escolhe os de sempre ou os da temporada; nas outras abas, o recorde
  const options = tab === 'records' ? VIEWS : cats.map((r) => ({ key: r.key, label: r.label }))
  const view = options.some((o) => o.key === views[tab]) ? views[tab]! : (options[0]?.key ?? '')
  const pickView = (key: string) => setViews((v) => ({ ...v, [tab]: key }))
  const title = options.find((o) => o.key === view)?.label ?? ''

  let body
  if (tab === 'winners') body = <Winners c={c} />
  else if (error) body = <ErrorBox>{error}</ErrorBox>
  else if (!records) body = null
  else if (tab === 'records') {
    // Como no CM: dos jogadores, só o artilheiro, os gols num jogo e as assistências
    const rows = records.filter((r) => r.group !== 'players' || REGISTERED_PLAYERS.includes(r.key))
    const shown = rows.flatMap((r) => {
      const e = view === 'all' ? r.best : r.current
      return e ? [{ r, e }] : []
    })
    body = shown.length ? (
      <Panel
        title={title}
        right={<PurpleMenu label="Ver" options={options} value={view} onChange={pickView} align="right" />}
        className="flex-1"
      >
        <div className="cm-zebra min-h-0 flex-1 overflow-auto">
          {shown.map(({ r, e }) => (
            <div key={r.key} className="flex h-[28px] items-center gap-3 px-3 text-[14px]">
              <span className="w-64 shrink-0 text-cm-text">{r.label}</span>
              <RecordText r={e} season={view === 'all'} />
            </div>
          ))}
        </div>
      </Panel>
    ) : (
      <Empty>{view === 'all' ? 'Ainda não há jogos desta competição no jogo.' : 'A temporada em curso ainda não tem jogos.'}</Empty>
    )
  } else {
    const cat = cats.find((r) => r.key === view)
    body = cat ? (
      <Panel
        title={title}
        right={<PurpleMenu label="Ver" options={options} value={view} onChange={pickView} align="right" />}
        className="flex-1"
      >
        <div className="cm-zebra min-h-0 flex-1 overflow-auto">
          {cat.seasons.map((e) => (
            <div key={e.season} className="flex h-[28px] items-center gap-3 px-3 text-[14px]">
              <span className="w-24 shrink-0 font-semibold tabular-nums text-cm-text">{e.season}</span>
              <RecordText r={e} />
            </div>
          ))}
        </div>
      </Panel>
    ) : (
      <Empty>Ainda não há jogos desta competição no jogo.</Empty>
    )
  }
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-2">
      <div className="-mx-2">
        <Tabs tabs={TABS} active={tab} onChange={setTab} />
      </div>
      {body}
    </div>
  )
}
