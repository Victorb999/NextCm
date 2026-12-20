import { useLoad } from '../useLoad'
import { Euro, Landmark, Star, Users, Zap } from 'lucide-react'
import { Fragment, useEffect, useState } from 'react'
import type { ReactNode } from 'react'
import { api } from '../api'
import type { BoardConfidence } from '../bindings/BoardConfidence'
import type { BoardLine } from '../bindings/BoardLine'
import type { BoardRequest } from '../bindings/BoardRequest'
import type { BoardView } from '../bindings/BoardView'
import type { FanTopic } from '../bindings/FanTopic'
import { BottomBar, ErrorBox, Link, Panel, ScreenHeader, Tabs } from '../components/Screen'
import { money, moneyStep, wage } from '../format'
import { useGame } from '../game'
import { useEscBack, useNav, useScreenState } from '../nav'

// "Confiança da Direcção" (menu do treinador): o que a direção pensa do treinador, das finanças,
// dos adeptos e dos jogadores valiosos, em parágrafos como no CM. "Pedido à Direcção" abre a
// Reunião com a Direcção e "Pedido à Liga" a Reunião com a Federação (as regras e as
// respostas vêm do core).

type Kind = 'board' | 'league'
const MEETINGS: Record<
  Kind,
  { title: string; prompt: string; list: () => Promise<BoardRequest[]>; ask: (key: string) => Promise<string> }
> = {
  board: {
    title: 'Reunião com a Diretoria',
    prompt: 'Escolha o que pedir à diretoria:',
    list: api.boardRequests,
    ask: api.boardRequest,
  },
  league: {
    title: 'Reunião com a Federação',
    prompt: 'Escolha o assunto para discutir com a Liga',
    list: api.leagueRequests,
    ask: api.leagueRequest,
  },
}

function Meeting({ kind, onClose }: { kind: Kind; onClose: (answer: string | null) => void }) {
  const meeting = MEETINGS[kind]
  const game = useGame()
  const [requests, setRequests] = useState<BoardRequest[]>([])
  const [chosen, setChosen] = useState<string | null>(null)
  const [error, setError] = useState<string | null>(null)

  useEffect(() => {
    meeting.list().then(setRequests, (e) => setError(String(e)))
  }, [meeting])

  const confirm = async () => {
    if (!chosen) return
    try {
      const answer = await meeting.ask(chosen)
      const info = await api.gameInfo()
      if (info) game.update(info)
      onClose(answer)
    } catch (e) {
      setError(String(e))
    }
  }
  const reason = requests.find((r) => r.key === chosen)?.reason

  return (
    <div className="flex h-full flex-col">
      <ScreenHeader icon={<Landmark size={22} />} eyebrow={game.info?.managerName} title={meeting.title} />
      <Panel title={meeting.prompt} className="mx-2 min-h-0 flex-1">
        <div className="cm-zebra min-h-0 flex-1 overflow-auto">
          {requests.map((r) => (
            <button
              key={r.key}
              disabled={!r.available}
              title={r.reason ?? undefined}
              onClick={() => setChosen(r.key)}
              className={`flex h-[34px] w-full items-center gap-3 px-4 text-left text-[16px] ${
                !r.available
                  ? 'cursor-default text-cm-purplehover'
                  : chosen === r.key
                    ? '!bg-cm-sel font-bold text-white'
                    : 'text-white hover:text-cm-yellow'
              }`}
            >
              <span className="min-w-0 flex-1 truncate">{r.label}</span>
              {!r.available && r.reason && <span className="max-w-[55%] truncate text-[12px] text-[#9a7fd1]">{r.reason}</span>}
            </button>
          ))}
        </div>
        {reason && <div className="border-t border-cm-line px-4 py-2 text-cm-magenta">{reason}</div>}
        <ErrorBox className="m-2">{error}</ErrorBox>
      </Panel>
      <BottomBar left="Cancelar" right="Confirmar" onLeft={() => onClose(null)} onRight={chosen ? () => void confirm() : undefined} />
    </div>
  )
}

type LineStyle = { icon: ReactNode; colour: string; bar: string }
const LINE_STYLE: Record<string, LineStyle> & { performance: LineStyle } = {
  performance: { icon: <Star size={20} />, colour: 'text-cm-mint', bar: 'bg-cm-dlgborder' },
  finances: { icon: <Euro size={20} />, colour: 'text-cm-orange', bar: 'bg-cm-orange' },
  fans: { icon: <Users size={20} />, colour: 'text-[#5bc0f0]', bar: 'bg-[#1e9cf0]' },
  players: { icon: <Zap size={20} />, colour: 'text-cm-purplelight', bar: 'bg-[#7c3aed]' },
}

/** O texto da frase com os nomes dos jogadores como ligações. */
function LineText({ line }: { line: BoardLine }) {
  const nav = useNav()
  if (!line.players.length) return <>{line.text}</>
  const parts: ReactNode[] = []
  let rest = line.text
  for (const [id, name] of line.players) {
    const at = rest.indexOf(name)
    if (at < 0) continue
    parts.push(rest.slice(0, at))
    parts.push(
      <Link key={id} className="font-bold text-cm-yellow" onClick={() => nav.go({ kind: 'person', id })}>
        {name}
      </Link>,
    )
    rest = rest.slice(at + name.length)
  }
  parts.push(rest)
  return (
    <>
      {parts.map((p, i) => (
        <Fragment key={i}>{p}</Fragment>
      ))}
    </>
  )
}

function LevelBar({ level, bar }: { level: number; bar: string }) {
  return (
    <div className="mt-1.5 h-1.5 overflow-hidden rounded bg-black/50">
      <div className={`h-full rounded ${bar}`} style={{ width: `${level}%` }} />
    </div>
  )
}

/** Um assunto da torcida: o porta-voz, as frases e a barra; o Resumo traz também os outros. */
function Supporters({ topic, all, onPick }: { topic: FanTopic; all: FanTopic[]; onPick: (key: string) => void }) {
  return (
    <Panel title={topic.label} className="shrink-0">
      <div className="px-4 py-3">
        <div className="text-[13px] text-cm-muted">
          <b className={LINE_STYLE.fans?.colour}>{topic.speaker}</b>, porta-voz da torcida
        </div>
        {topic.lines.map((l, i) => (
          <div key={i} className={i ? 'mt-1 text-[15px] text-cm-text' : 'text-[17px] leading-snug text-white'}>
            <LineText line={l} />
          </div>
        ))}
        <LevelBar level={topic.level} bar={LINE_STYLE.fans?.bar ?? ''} />
      </div>
      {topic.key === 'summary' && (
        <div className="cm-zebra border-t border-cm-line">
          {all
            .filter((t) => t.key !== 'summary')
            .map((t) => (
              <div key={t.key} className="px-4 py-2">
                <Link className="font-bold text-cm-mint" onClick={() => onPick(t.key)}>
                  {t.label}
                </Link>
                <div className="text-[15px] text-white">{t.lines[0]?.text}</div>
                <LevelBar level={t.level} bar={LINE_STYLE.fans?.bar ?? ''} />
              </div>
            ))}
        </div>
      )}
    </Panel>
  )
}

/** Equilibrar orçamentos (como no FM): uma barra entre os fundos de transferências e a folha
 * semanal. Os limites e o custo vêm do core; ao largar a barra, o core grava. */
function BudgetBalance({ onChange }: { onChange: () => void }) {
  const game = useGame()
  const [b, setB] = useState<BoardView | null>(null)
  const [value, setValue] = useState(0)
  const [error, setError] = useState<string | null>(null)
  useLoad(
    () => api.boardView(),
    [],
    (v) => {
      setB(v)
      setValue(v.wageShift)
    },
    setError,
  )
  if (!b || b.sacked) return null
  const commit = async (shift: number) => {
    if (shift === b.wageShift) return
    try {
      const v = await api.setWageShift(shift)
      setB(v)
      setValue(v.wageShift)
      setError(null)
      onChange()
      const info = await api.gameInfo()
      if (info) game.update(info)
    } catch (e) {
      setError(String(e))
    }
  }
  const moved = value - b.wageShift
  // Nunca acima do que o saldo cobre (o core corta igual ao gravar)
  const covered = b.baseFunds === null ? 0 : b.baseFunds - value * b.shiftWeeks
  const funds = Math.max(0, Math.min(b.transferBudget - moved * b.shiftWeeks, covered))
  const wages = b.wageBudget + moved
  const step = Math.max(100, moneyStep(b.wageBudget) / 5)
  return (
    <div className="flex shrink-0 flex-col gap-1 rounded-md bg-cm-surface px-4 py-2 font-mono text-[12px] uppercase tracking-wider text-cm-dim">
      <div className="flex items-center justify-between">
        <span>
          Transferências: <b className="text-cm-mint">{money(funds) || '€0'}</b>
        </span>
        <span className="text-cm-orange">Equilibrar orçamentos</span>
        <span>
          Salários: <b className="normal-case text-white">{wage(wages)}</b>
        </span>
      </div>
      <input
        type="range"
        className="cm-slider"
        aria-label="Equilibrar orçamentos"
        min={b.shiftMin}
        max={b.shiftMax}
        step={step}
        value={value}
        disabled={b.shiftMin >= b.shiftMax}
        onChange={(e) => setValue(Number(e.target.value))}
        onPointerUp={() => commit(value)}
        onKeyUp={() => commit(value)}
      />
      {b.baseFunds === null ? (
        <span className="normal-case tracking-normal text-cm-yellow">
          Com as dívidas do clube (ou o fair-play), a Diretoria não libera fundos para transferências.
        </span>
      ) : (
        b.baseFunds < 0 && (
          <span className="normal-case tracking-normal text-cm-yellow">
            O saldo do clube está {money(-b.baseFunds)} abaixo da reserva da Diretoria: tirar da folha só dá fundos depois de cobrir isso.
            As receitas da temporada vão diminuindo esse buraco.
          </span>
        )
      )}
      {error && <span className="normal-case text-cm-red">{error}</span>}
    </div>
  )
}

export default function BoardPage() {
  const nav = useNav()
  useEscBack()
  const [view, setView] = useState<BoardConfidence | null>(null)
  const [meeting, setMeeting] = useState<Kind | null>(null)
  const [tab, setTab] = useScreenState('tab', 'board')
  const [error, setError] = useState<string | null>(null)

  useLoad(() => api.boardConfidence(), [], setView, setError)

  if (meeting) {
    return (
      <Meeting
        kind={meeting}
        onClose={(a) => {
          setMeeting(null)
          // A resposta chega como mensagem: volta às Notícias, como no CM
          if (a) nav.go({ kind: 'news', latest: true })
        }}
      />
    )
  }

  const topics = view?.supporters ?? []
  const topic = topics.find((t) => t.key === tab)

  return (
    <div className="flex h-full flex-col">
      <ScreenHeader
        club={view?.club}
        eyebrow={<span className="text-cm-orange">{view ? `${view.club.name}${view.division ? ` · ${view.division}` : ''}` : ''}</span>}
        title="Confiança da Diretoria"
        right={
          <>
            <button className="cm-purple h-8 px-4" onClick={() => setMeeting('board')}>
              Pedido à Diretoria
            </button>
            <button className="cm-purple h-8 px-4" onClick={() => setMeeting('league')}>
              Pedido à Liga
            </button>
          </>
        }
      />
      <Tabs
        tabs={[
          { key: 'board', label: 'Diretoria' },
          ...topics.map((t) => ({ key: t.key, label: t.key === 'summary' ? 'Torcida' : t.label })),
        ]}
        active={topic ? tab : 'board'}
        onChange={setTab}
      />
      <div className="mx-2 mt-2 flex min-h-0 flex-1 flex-col gap-2 overflow-auto">
        <ErrorBox>{error}</ErrorBox>
        {topic && <Supporters topic={topic} all={topics} onPick={setTab} />}
        <div className={`shrink-0 overflow-hidden rounded-md bg-cm-surface ${topic ? 'hidden' : ''}`}>
          <div className="cm-zebra">
            {view?.lines.map((l) => {
              const st = LINE_STYLE[l.kind] ?? LINE_STYLE.performance
              return (
                <div key={l.kind} className="flex items-center gap-4 px-4 py-3">
                  <span className={`flex size-10 shrink-0 items-center justify-center rounded bg-black/40 ${st.colour}`}>{st.icon}</span>
                  <div className="min-w-0 flex-1">
                    <div className={`font-mono text-[11px] font-bold uppercase tracking-[0.12em] ${st.colour}`}>{l.label}</div>
                    <div className="text-[17px] leading-snug text-white">
                      <LineText line={l} />
                    </div>
                    {l.level !== null && <LevelBar level={l.level} bar={st.bar} />}
                  </div>
                </div>
              )
            })}
          </div>
        </div>
        {view && !topic && (
          <div className="flex shrink-0 flex-wrap gap-x-6 gap-y-1 rounded-md bg-cm-surface px-4 py-2 font-mono text-[12px] uppercase tracking-wider text-cm-dim">
            <span>
              Expectativa: <b className="normal-case text-white">{view.goal.charAt(0).toUpperCase() + view.goal.slice(1)}</b>
            </span>
            <span>
              Orçamento: <b className="text-cm-mint">{money(view.transferBudget) || '€0'}</b>
            </span>
            <span>
              Massa salarial: <b className="normal-case text-white">{wage(view.wageBill)}</b> / {wage(view.wageBudget)}
            </span>
          </div>
        )}
        {view && !topic && <BudgetBalance onChange={() => api.boardConfidence().then(setView, (e) => setError(String(e)))} />}
      </div>
      <BottomBar onLeft={nav.back} />
    </div>
  )
}
