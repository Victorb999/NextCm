import type { Fixture } from '../bindings/Fixture'
import type { LeagueProgress } from '../bindings/LeagueProgress'
import type { StandingRow } from '../bindings/StandingRow'
import { matchDate, pensText } from '../format'
import { useNav } from '../nav'
import { Empty, Link } from './Screen'

// As telas do Próximo Jogo, como as do CM: "Progresso No Campeonato" e "Últimos Jogos Com".

/** Medidas do gráfico, em unidades do SVG. */
const W = 640
const H = 400
const LEFT = 30
const TOP = 12
const BOTTOM = 40

/** A posição dos dois clubes ao fim de cada rodada (o clube da página a vermelho, o adversário a
 * amarelo) e a classificação ao lado. */
export function ProgressChart({ progress, clubId, fixture }: { progress: LeagueProgress; clubId: number; fixture: Fixture }) {
  const nav = useNav()
  const { rounds, table } = progress
  const atHome = fixture.home.id === clubId
  const us = atHome ? fixture.home : fixture.away
  const them = atHome ? fixture.away : fixture.home
  const x = (round: number) => LEFT + ((round - 1) * (W - LEFT - 10)) / Math.max(1, rounds - 1)
  const y = (place: number) => TOP + ((place - 1) * (H - TOP - BOTTOM)) / Math.max(1, table.length - 1)
  const line = (places: number[], stroke: string) => {
    const last = places[places.length - 1]
    if (last === undefined) return null
    return (
      <>
        <polyline points={places.map((p, i) => `${x(i + 1)},${y(p)}`).join(' ')} fill="none" className={stroke} strokeWidth="2" />
        <circle cx={x(places.length)} cy={y(last)} r="3" fill="none" className={stroke} strokeWidth="2" />
      </>
    )
  }
  const every = (n: number, max: number) => Array.from({ length: n }, (_, i) => i + 1).filter((v) => n <= max || v % 2 === 1)
  const label = 'fill-white font-mono text-[11px]'
  return (
    <div className="flex min-h-0 flex-1 gap-2 p-2">
      <svg
        viewBox={`0 0 ${W} ${H}`}
        className="min-h-0 min-w-0 flex-1"
        role="img"
        aria-label={`Posição de ${us.shortName} e ${them.shortName} por rodada`}
      >
        {Array.from({ length: rounds }, (_, i) => (
          <line key={i} x1={x(i + 1)} x2={x(i + 1)} y1={y(1)} y2={y(table.length)} className="stroke-cm-purple" strokeWidth="0.7" />
        ))}
        {table.map((_, i) => (
          <line key={i} x1={x(1)} x2={x(rounds)} y1={y(i + 1)} y2={y(i + 1)} className="stroke-cm-purple" strokeWidth="0.7" />
        ))}
        {every(table.length, 20).map((p) => (
          <text key={p} x={LEFT - 8} y={y(p)} textAnchor="end" dominantBaseline="middle" className={label}>
            {p}
          </text>
        ))}
        {every(rounds, 20).map((r) => (
          <text key={r} x={x(r)} y={H - BOTTOM + 16} textAnchor="middle" className={label}>
            {r}
          </text>
        ))}
        <text x={(LEFT + W) / 2} y={H - 6} textAnchor="middle" className="fill-white text-[12px] font-semibold">
          Rodada
        </text>
        {line(atHome ? progress.away : progress.home, 'stroke-cm-yellow')}
        {line(atHome ? progress.home : progress.away, 'stroke-cm-red')}
      </svg>
      <div className="cm-zebra w-52 shrink-0 self-stretch overflow-auto">
        {table.map((r) => (
          <div key={r.club.id} className="flex h-[22px] items-center gap-2 px-1">
            <span className="cm-cell w-10 shrink-0 text-center font-mono text-[12px] leading-[18px] text-white">{r.position}º</span>
            <Link
              onClick={() => nav.go({ kind: 'club', id: r.club.id })}
              className={`truncate text-[14px] font-semibold ${
                r.club.id === us.id ? 'text-cm-red' : r.club.id === them.id ? 'text-cm-yellow' : 'text-white'
              }`}
            >
              {r.club.shortName}
            </Link>
          </div>
        ))}
      </div>
    </div>
  )
}

/** Todos os jogos entre os dois clubes no save, com o saldo de cada um em cima. */
export function Meetings({ meetings, table, clubId }: { meetings: Fixture[]; table: StandingRow[]; clubId: number }) {
  const nav = useNav()
  if (meetings.length === 0) return <Empty>Os dois times ainda não se enfrentaram neste jogo salvo.</Empty>
  const cells = (r: StandingRow) => [r.played, r.won, r.drawn, r.lost, r.goalsFor, r.goalsAgainst, r.points]
  const name = (club: Fixture['home'], className: string) => (
    <Link
      onClick={() => nav.go({ kind: 'club', id: club.id })}
      className={`${className} ${club.id === clubId ? 'text-cm-yellow' : 'text-white'}`}
    >
      {club.shortName}
    </Link>
  )
  return (
    <div className="flex min-h-0 flex-1 flex-col gap-2 p-2">
      <table className="w-full shrink-0 border-collapse">
        <thead>
          <tr className="h-6 text-[13px] text-white">
            <th colSpan={2} />
            {['J', 'V', 'E', 'D', 'M', 'S', 'P'].map((h) => (
              <th key={h} className="w-14 bg-cm-head">
                {h}
              </th>
            ))}
          </tr>
        </thead>
        <tbody>
          {table.map((r) => (
            <tr key={r.club.id} className="h-7">
              <td className="w-14 text-center font-mono text-[13px] text-white">{r.position}º</td>
              <td className="px-3">{name(r.club, 'font-title text-[19px]')}</td>
              {cells(r).map((v, i) => (
                <td key={i} className="text-center text-[14px] font-semibold tabular-nums text-white">
                  {v}
                </td>
              ))}
            </tr>
          ))}
        </tbody>
      </table>
      <div className="cm-zebra min-h-0 flex-1 overflow-auto">
        {meetings.map((f) => (
          <div key={f.id} className="flex h-7 items-center gap-3 px-3">
            <span className="cm-cell w-28 shrink-0 text-center text-[13px] text-white">{matchDate(f.date)}</span>
            {name(f.home, 'min-w-0 flex-1 truncate text-right text-[15px] font-semibold')}
            <button
              className="cm-cell w-16 shrink-0 text-center tabular-nums text-cm-yellow hover:text-white"
              title={pensText(f).trim() || 'Ver o jogo'}
              onClick={() => nav.go({ kind: 'match', id: f.id })}
            >
              {`${f.homeGoals}:${f.awayGoals}`}
            </button>
            {name(f.away, 'min-w-0 flex-1 truncate text-[15px] font-semibold')}
            <span className="w-6 shrink-0 text-center font-bold text-cm-magenta">{f.neutral ? 'N' : f.home.id === clubId ? 'C' : 'F'}</span>
            <span className="w-52 shrink-0 truncate text-cm-orange" title={f.label}>
              {f.competition}
            </span>
          </div>
        ))}
      </div>
    </div>
  )
}
