import { LayoutDashboard } from 'lucide-react'
import { useEffect, useState, type ReactNode } from 'react'
import { api } from '../api'
import type { BoardView } from '../bindings/BoardView'
import type { ClubFinances } from '../bindings/ClubFinances'
import type { ClubProfile } from '../bindings/ClubProfile'
import type { Fixture } from '../bindings/Fixture'
import type { SquadPlayer } from '../bindings/SquadPlayer'
import { BottomBar, Empty, Link, Panel, ScreenHeader } from '../components/Screen'
import { cmDate, money, wage } from '../format'
import { useGame } from '../game'
import { useEscBack, useNav } from '../nav'

// Visão Geral do treinador (5.0, item 8; o "Manager Overview" do FM08): o próximo jogo, as
// competições, os jogos, as estatísticas e o dinheiro do clube numa tela, cada linha um link.
// Só junta o que outras telas já mostram: os números vêm todos do core.

/** Amigáveis (competição 72) não contam nas estatísticas. */
const FRIENDLY = 72

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex h-7 items-center justify-between gap-3 px-3 text-[14px]">
      <span className="shrink-0 text-cm-muted">{label}</span>
      <span className="min-w-0 truncate text-right font-bold text-cm-yellow">{children}</span>
    </div>
  )
}

/** O melhor do elenco numa estatística ("Kane (12)"), ou "-". */
function best(players: SquadPlayer[], stat: (p: SquadPlayer) => number, show: (p: SquadPlayer) => string, open: (id: number) => void) {
  const top = players.filter((p) => stat(p) > 0).sort((a, b) => stat(b) - stat(a))[0]
  return top ? <Link onClick={() => open(top.id)}>{`${top.listName} (${show(top)})`}</Link> : '-'
}

export default function OverviewPage() {
  const nav = useNav()
  const game = useGame()
  useEscBack()
  const club = game.info?.club
  const [profile, setProfile] = useState<ClubProfile | null>(null)
  const [fixtures, setFixtures] = useState<Fixture[]>([])
  const [finances, setFinances] = useState<ClubFinances | null>(null)
  const [board, setBoard] = useState<BoardView | null>(null)
  useEffect(() => {
    if (!club) return
    api.getClub(club.id).then(setProfile, () => setProfile(null))
    api.clubFixtures(club.id).then(setFixtures, () => setFixtures([]))
    api.clubFinances(club.id).then(setFinances, () => setFinances(null))
    api.boardView().then(setBoard, () => setBoard(null))
  }, [club, game.info?.date])
  if (!club) return null

  const openClub = (id: number) => nav.go({ kind: 'club', id })
  const openPerson = (id: number) => nav.go({ kind: 'person', id })
  const played = fixtures.filter((f) => f.homeGoals !== null && f.awayGoals !== null)
  const upcoming = fixtures.filter((f) => f.homeGoals === null)
  const next = upcoming[0]
  const opponent = (f: Fixture) => (f.home.id === club.id ? f.away : f.home)
  // Placar do ponto de vista do clube: "V 2-1", "E 0-0", "D 0-3"
  const result = (f: Fixture) => {
    const home = f.home.id === club.id
    const [own, other] = home ? [f.homeGoals ?? 0, f.awayGoals ?? 0] : [f.awayGoals ?? 0, f.homeGoals ?? 0]
    return { own, other, mark: own > other ? 'V' : own < other ? 'D' : 'E' }
  }
  const last = next && [...played].reverse().find((f) => opponent(f).id === opponent(next).id)

  // Competições: a liga com o lugar e as outras com o próximo jogo ou o último resultado
  const others = [
    ...new Map(fixtures.filter((f) => f.competitionId !== FRIENDLY).map((f) => [f.competitionId, f.competition])).entries(),
  ].filter(([id]) => id !== profile?.division?.id)
  const official = played.filter((f) => f.competitionId !== FRIENDLY)
  const tally = official.reduce(
    (t, f) => {
      const r = result(f)
      return { v: t.v + +(r.mark === 'V'), e: t.e + +(r.mark === 'E'), d: t.d + +(r.mark === 'D'), gm: t.gm + r.own, gs: t.gs + r.other }
    },
    { v: 0, e: 0, d: 0, gm: 0, gs: 0 },
  )
  const players = profile?.players.filter((p) => !p.loanedOut) ?? []
  const rated = players.filter((p) => p.apps >= 3 && p.rating !== null)
  const season = finances?.result.amounts[2]

  const list = [...played.slice(-4), ...upcoming.slice(0, 6)]
  return (
    <div className="flex h-full flex-col">
      <ScreenHeader icon={<LayoutDashboard size={22} />} club={club} eyebrow={game.info?.managerName} title="Visão Geral" />
      <div className="mx-2 grid min-h-0 flex-1 grid-cols-2 gap-2 overflow-auto pb-1">
        <div className="flex flex-col gap-2">
          <Panel title="Próximo Jogo">
            {next ? (
              <div className="cm-zebra">
                <Row label="Adversário">
                  <Link onClick={() => openClub(opponent(next).id)}>{opponent(next).shortName}</Link>
                </Row>
                <Row label="Competição">
                  <Link onClick={() => nav.go({ kind: 'competition', id: next.competitionId })}>{next.competition}</Link>
                </Row>
                <Row label="Data">{`${cmDate(next.date)}, ${next.time}`}</Row>
                <Row label="Local">{next.neutral ? 'Campo neutro' : next.home.id === club.id ? 'Em casa' : 'Fora'}</Row>
                <Row label="Último confronto">
                  {last ? (
                    <Link onClick={() => nav.go({ kind: 'match', id: last.id })}>
                      {`${last.home.shortName} ${last.homeGoals}-${last.awayGoals} ${last.away.shortName}`}
                    </Link>
                  ) : (
                    'Nenhum nesta temporada'
                  )}
                </Row>
              </div>
            ) : (
              <Empty>Sem jogos marcados.</Empty>
            )}
          </Panel>
          <Panel title="Competições">
            <div className="cm-zebra">
              {profile?.division && (
                <Row label={profile.division.name}>
                  <Link onClick={() => nav.go({ kind: 'competition', id: profile.division!.id })}>
                    {profile.leaguePosition ? `${profile.leaguePosition}º` : '-'}
                  </Link>
                </Row>
              )}
              {others.map(([id, name]) => {
                const coming = upcoming.find((f) => f.competitionId === id)
                const done = [...played].reverse().find((f) => f.competitionId === id)
                return (
                  <Row key={id} label={name}>
                    <Link onClick={() => nav.go({ kind: 'competition', id })}>
                      {coming
                        ? `${coming.label}: ${cmDate(coming.date)}`
                        : done
                          ? `${done.label}: ${result(done).mark} ${result(done).own}-${result(done).other}`
                          : '-'}
                    </Link>
                  </Row>
                )
              })}
            </div>
          </Panel>
          <Panel title="Estatísticas dos Jogadores">
            <div className="cm-zebra">
              <Row label="Artilheiro">
                {best(
                  players,
                  (p) => p.goals,
                  (p) => String(p.goals),
                  openPerson,
                )}
              </Row>
              <Row label="Assistências">
                {best(
                  players,
                  (p) => p.assists,
                  (p) => String(p.assists),
                  openPerson,
                )}
              </Row>
              <Row label="Melhor em Campo">
                {best(
                  players,
                  (p) => p.mom,
                  (p) => String(p.mom),
                  openPerson,
                )}
              </Row>
              <Row label="Nota Média">
                {best(
                  rated,
                  (p) => p.rating ?? 0,
                  (p) => (p.rating ?? 0).toFixed(2),
                  openPerson,
                )}
              </Row>
            </div>
          </Panel>
        </div>
        <div className="flex flex-col gap-2">
          <Panel title="Jogos e Resultados">
            {list.length === 0 ? (
              <Empty>Sem jogos.</Empty>
            ) : (
              <div className="cm-zebra">
                {list.map((f) => {
                  const r = f.homeGoals === null ? null : result(f)
                  return (
                    <div key={f.id} className="flex h-7 items-center gap-3 px-3 text-[14px]">
                      <span className="w-20 shrink-0 tabular-nums text-cm-muted">{cmDate(f.date)}</span>
                      <span className="w-6 shrink-0 text-center font-mono text-[12px] text-cm-muted">
                        {f.home.id === club.id ? 'C' : 'F'}
                      </span>
                      <Link className="min-w-0 flex-1 truncate text-white" onClick={() => openClub(opponent(f).id)}>
                        {opponent(f).shortName}
                      </Link>
                      <span className="w-40 shrink-0 truncate text-[12.5px] text-cm-muted">{f.competition}</span>
                      <span className="w-16 shrink-0 text-right font-bold tabular-nums text-cm-yellow">
                        {r ? <Link onClick={() => nav.go({ kind: 'match', id: f.id })}>{`${r.mark} ${r.own}-${r.other}`}</Link> : f.time}
                      </span>
                    </div>
                  )
                })}
              </div>
            )}
          </Panel>
          <Panel title="Estatísticas do Time">
            <div className="cm-zebra">
              <Row label="Jogos">{`${official.length} (${tally.v} V, ${tally.e} E, ${tally.d} D)`}</Row>
              <Row label="Gols Marcados">{tally.gm}</Row>
              <Row label="Gols Sofridos">{tally.gs}</Row>
            </div>
          </Panel>
          <Panel title="Finanças">
            <div className="cm-zebra">
              <Row label="Saldo">{money(finances?.cash)}</Row>
              <Row label="Lucro/Prejuízo na Temporada">{season === undefined ? '-' : money(season)}</Row>
              <Row label="Orçamento de Transferências">{money(board?.transferBudget)}</Row>
            </div>
          </Panel>
          <Panel title="Salários">
            <div className="cm-zebra">
              <Row label="Orçamento Salarial">{wage(board?.wageBudget)}</Row>
              <Row label="Folha Atual">{wage(board?.wageBill)}</Row>
              <Row label="Diferença">{board ? wage(board.wageBudget - board.wageBill) : '-'}</Row>
            </div>
          </Panel>
        </div>
      </div>
      <BottomBar onLeft={nav.canBack ? nav.back : undefined} onRight={nav.canForward ? nav.forward : undefined} />
    </div>
  )
}
