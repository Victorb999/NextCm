import { useLoad } from '../useLoad'
import { useState } from 'react'
import { api } from '../api'
import type { ClubProfile } from '../bindings/ClubProfile'
import type { ClubRecords } from '../bindings/ClubRecords'
import { BottomBar, Empty, ErrorBox, Link, Panel, PanelTitle, PurpleMenu, ScreenHeader, Tabs } from '../components/Screen'
import { RecordText } from './competition/HistoryPanel'
import { useEscBack, useNav, useScreenState } from '../nav'

const TABS = [
  { key: 'competitions', label: 'Competições' },
  { key: 'milestones', label: 'Marcos Significativos' },
  { key: 'records', label: 'Registros' },
  { key: 'positions', label: 'Classificações' },
  { key: 'crowd', label: 'Público' },
]

const BOTTOM = [
  { key: 'results', label: 'Resultados' },
  { key: 'streaks', label: 'Sequências' },
  { key: 'players', label: 'Jogadores' },
  { key: 'transfers', label: 'Transferências' },
]

const VIEWS = [
  { key: 'all', label: 'Recente' },
  { key: 'current', label: 'Esta Temp.' },
]

const ordinal = (n: number) => `${n}º`

function Competitions({ c }: { c: ClubProfile }) {
  const nav = useNav()
  if (c.honours.length === 0) return <Empty>Nenhum título registrado.</Empty>
  return (
    <div className="min-h-0 flex-1 overflow-auto">
      <PanelTitle title="Títulos" />
      <div className="cm-zebra">
        {c.honours.map((h) => (
          <div key={h.competition.id} className="px-4 py-1.5">
            <div className="flex items-center gap-2">
              <Link
                onClick={() => nav.go({ kind: 'competition', id: h.competition.id })}
                className="flex-1 truncate text-[15px] font-semibold text-white"
              >
                {h.competition.name}
              </Link>
              {h.won.length > 0 && <span className="font-bold text-cm-yellow">{h.won.length}× campeão</span>}
              {h.runnerUp.length > 0 && <span className="text-cm-muted">{h.runnerUp.length}× vice</span>}
            </div>
            {h.won.length > 0 && <div className="text-[13px] text-cm-yellow">Campeão: {h.won.join(', ')}</div>}
            {h.runnerUp.length > 0 && <div className="text-[13px] text-cm-muted">Vice: {h.runnerUp.join(', ')}</div>}
          </div>
        ))}
      </div>
    </div>
  )
}

/** Sem temporadas jogadas: a posição anterior do banco. */
function LastPosition({ c }: { c: ClubProfile }) {
  const nav = useNav()
  if (!c.lastDivision || !c.lastPosition) return <Empty>Sem classificações registradas.</Empty>
  return (
    <div>
      <PanelTitle title="Recente" />
      <div className="flex h-7 items-center gap-3 px-4 text-[14px]">
        {/* O patch guarda só a posição "anterior", sem dizer de que ano */}
        <span className="w-32 text-white">Temporada anterior</span>
        <Link onClick={() => nav.go({ kind: 'competition', id: c.lastDivision!.id })} className="flex-1 text-cm-yellow">
          {c.lastDivision.name}
        </Link>
        <span className="font-bold text-cm-yellow">{ordinal(c.lastPosition)}</span>
      </div>
    </div>
  )
}

/** Marcos Significativos: a data e o marco, do mais recente. */
function Milestones({ h }: { h: ClubRecords }) {
  if (h.milestones.length === 0) return <Empty>Nenhum marco registrado no jogo.</Empty>
  return (
    <div className="cm-zebra min-h-0 flex-1 overflow-auto">
      {h.milestones.map((m, i) => (
        <div key={i} className="flex h-[28px] items-center gap-3 px-3 text-[14px]">
          <span className="w-24 shrink-0 font-semibold tabular-nums text-cm-text">{m.season}</span>
          <RecordText r={m} />
        </div>
      ))}
    </div>
  )
}

/** As abas com o Ver: Registros (todos, os de sempre ou da temporada) e o recordista de cada temporada nas outras. */
function RecordsTab({
  h,
  tab,
  view: chosen,
  onView,
  fallback,
}: {
  h: ClubRecords
  tab: string
  view: string | undefined
  onView: (key: string) => void
  fallback: React.ReactNode
}) {
  const cats = h.records.filter((r) => r.group === tab)
  const options = tab === 'records' ? VIEWS : cats.map((r) => ({ key: r.key, label: r.label }))
  const view = options.some((o) => o.key === chosen) ? chosen! : (options[0]?.key ?? '')
  const title = options.find((o) => o.key === view)?.label ?? ''
  const menu = <PurpleMenu label="Ver" options={options} value={view} onChange={onView} align="right" />
  if (tab === 'records') {
    const shown = h.records.flatMap((r) => {
      const e = view === 'all' ? r.best : r.current
      return e ? [{ r, e }] : []
    })
    if (shown.length === 0)
      return <Empty>{view === 'all' ? 'Ainda não há jogos do clube no jogo.' : 'A temporada em curso ainda não tem jogos.'}</Empty>
    return (
      <Panel title={title} right={menu} className="flex-1">
        <div className="cm-zebra min-h-0 flex-1 overflow-auto">
          {shown.map(({ r, e }) => (
            <div key={r.key} className="flex h-[28px] items-center gap-3 px-3 text-[14px]">
              <span className="w-72 shrink-0 text-cm-text">{r.label}</span>
              <RecordText r={e} season={view === 'all'} />
            </div>
          ))}
        </div>
      </Panel>
    )
  }
  const cat = cats.find((r) => r.key === view)
  if (!cat) return fallback
  return (
    <Panel title={title} right={menu} className="flex-1">
      <div className="cm-zebra min-h-0 flex-1 overflow-auto">
        {cat.seasons.map((e, i) => (
          <div key={i} className="flex h-[28px] items-center gap-3 px-3 text-[14px]">
            <span className="w-24 shrink-0 font-semibold tabular-nums text-cm-text">{e.season}</span>
            <RecordText r={e} />
          </div>
        ))}
      </div>
    </Panel>
  )
}

/** Tela "Histórico <clube>" como no CM: os títulos, os marcos, os recordes e o recordista de cada temporada. */
export default function ClubHistoryPage({ id }: { id: number }) {
  const nav = useNav()
  useEscBack()
  const [club, setClub] = useState<ClubProfile | null>(null)
  const [records, setRecords] = useState<ClubRecords | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [tab, setTab] = useScreenState('tab', 'competitions')
  const [views, setViews] = useScreenState<Record<string, string>>('views', {})

  useLoad(() => api.getClub(id), [id], setClub, setError)
  useLoad(() => api.clubRecords(id), [id], setRecords, setError)

  const empty =
    tab === 'positions' && club ? (
      <LastPosition c={club} />
    ) : (
      <Empty>{tab === 'transfers' ? 'Nenhuma transferência com valor no jogo.' : 'Ainda não há jogos do clube no jogo.'}</Empty>
    )
  return (
    <div className="flex h-full flex-col">
      <ScreenHeader club={club?.club} eyebrow={club?.club.name} title="Histórico" />
      <Tabs tabs={TABS} active={tab} onChange={setTab} />
      <div className="mx-2 mt-2 flex min-h-0 flex-1 flex-col rounded-md bg-cm-surface">
        <ErrorBox>{error}</ErrorBox>
        {club && tab === 'competitions' && <Competitions c={club} />}
        {records && tab === 'milestones' && <Milestones h={records} />}
        {records && tab !== 'competitions' && tab !== 'milestones' && (
          <RecordsTab h={records} tab={tab} view={views[tab]} onView={(key) => setViews((v) => ({ ...v, [tab]: key }))} fallback={empty} />
        )}
      </div>
      <div className="mt-1.5">
        <Tabs tabs={BOTTOM} active={tab} onChange={setTab} />
      </div>
      <BottomBar onLeft={nav.canBack ? nav.back : undefined} onRight={nav.canForward ? nav.forward : undefined} />
    </div>
  )
}
