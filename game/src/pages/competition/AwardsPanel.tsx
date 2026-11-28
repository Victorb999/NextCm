import { useState } from 'react'
import { api } from '../../api'
import type { AwardLine } from '../../bindings/AwardLine'
import PitchField from '../../components/PitchField'
import { Empty, ErrorBox, Link, Panel, PurpleMenu } from '../../components/Screen'
import { useNav, useScreenState } from '../../nav'
import { useLoad } from '../../useLoad'

// A aba Prêmios da competição: uma temporada de cada vez (escolhida no menu), com os prêmios
// da temporada e os do mês à esquerda e o Time da Temporada no campo, como no CM.

const MONTHS = ['Janeiro', 'Fevereiro', 'Março', 'Abril', 'Maio', 'Junho', 'Julho', 'Agosto', 'Setembro', 'Outubro', 'Novembro', 'Dezembro']

/** O mês premiado: o prêmio do mês sai no dia 1 do mês seguinte. */
function awardedMonth(date: string) {
  const month = Number(date.slice(5, 7))
  return MONTHS[(month + 10) % 12] ?? ''
}

/** O valor de um prêmio: a nota média, os gols ou os pontos do treinador. */
function valueText(a: AwardLine) {
  if (a.value === null) return ''
  if (a.kind === 'top_scorer') return `${a.value} gols`
  if (a.kind.startsWith('manager')) return ''
  return a.value.toFixed(2).replace('.', ',')
}

function Line({ a, label }: { a: AwardLine; label: string }) {
  const nav = useNav()
  return (
    <div className="flex h-7 items-center gap-3 px-3 text-[14px]">
      <span className="w-40 shrink-0 text-cm-text">{label}</span>
      <span className="min-w-0 flex-1 truncate font-semibold text-white">
        <Link onClick={() => nav.go({ kind: 'person', id: a.personId })}>{a.name}</Link>
      </span>
      <span className="w-40 shrink-0 truncate text-cm-lilac">
        {a.club && <Link onClick={() => a.club && nav.go({ kind: 'club', id: a.club.id })}>{a.club.shortName}</Link>}
      </span>
      <span className="w-20 shrink-0 text-right font-mono text-cm-yellow">{valueText(a)}</span>
    </div>
  )
}

/** Os lugares do 4-4-2 do Time da Temporada (o core manda goleiro, 4 defensores, 4 meias e 2
 * atacantes, nessa ordem), em % do campo com o ataque para cima. */
const SPOTS: [number, number][] = [
  [50, 89],
  [14, 70],
  [38, 73],
  [62, 73],
  [86, 70],
  [14, 45],
  [38, 48],
  [62, 48],
  [86, 45],
  [36, 20],
  [64, 20],
]

function TeamPitch({ team }: { team: AwardLine[] }) {
  const nav = useNav()
  return (
    <div className="flex min-h-0 flex-1 items-center justify-center overflow-hidden p-2 [container-type:size]">
      <PitchField style={{ width: 'min(100cqw, 100cqh * 0.7)' }}>
        {team.slice(0, SPOTS.length).map((a, i) => {
          const [x, y] = SPOTS[i]!
          return (
            <button
              key={a.personId}
              onClick={() => nav.go({ kind: 'person', id: a.personId })}
              className="absolute flex -translate-x-1/2 -translate-y-1/2 flex-col items-center gap-1"
              style={{ left: `${x}%`, top: `${y}%` }}
              title={a.club ? `${a.name} (${a.club.shortName})` : a.name}
            >
              <span
                className={`size-6 rounded-lg shadow-[0_2px_6px_rgba(0,0,0,0.5)] ${i === 0 ? 'bg-cm-mint' : 'bg-snow ring-1 ring-ink/40'}`}
                style={i > 0 && a.club?.bg ? { background: a.club.bg } : undefined}
              />
              <span className="flex flex-col items-center rounded bg-ink/75 px-1.5 leading-[16px]">
                <span className="whitespace-nowrap text-[12px] font-bold text-snow">{a.name}</span>
                {a.club && <span className="whitespace-nowrap text-[11px] text-cm-yellow">{a.club.shortName}</span>}
              </span>
            </button>
          )
        })}
      </PitchField>
    </div>
  )
}

export default function AwardsPanel({ id }: { id: number }) {
  const [awards, setAwards] = useState<AwardLine[] | null>(null)
  const [error, setError] = useState<string | null>(null)
  const [pick, setPick] = useScreenState('awardSeason', '')
  useLoad(() => api.competitionAwards(id), [id], setAwards, setError)
  if (error) return <ErrorBox>{error}</ErrorBox>
  if (!awards) return null
  if (!awards.length)
    return <Empty>Ainda não há prêmios nesta competição: os do mês saem no dia 1 e os da temporada quando ela acaba.</Empty>
  const seasons = [...new Set(awards.map((a) => a.season))]
  const season = seasons.includes(pick) ? pick : seasons[0]!
  const list = awards.filter((a) => a.season === season)
  const year = list.filter((a) => !a.monthly && a.kind !== 'team_season')
  const team = list.filter((a) => a.kind === 'team_season')
  const months = [...new Set(list.filter((a) => a.monthly).map((a) => a.date))]
  return (
    <div className="flex min-h-0 flex-1 gap-2">
      <Panel
        title={`Temporada ${season}`}
        right={
          <PurpleMenu label={season} options={seasons.map((s) => ({ key: s, label: s }))} value={season} onChange={setPick} align="right" />
        }
        className="min-w-0 flex-1"
      >
        <div className="min-h-0 flex-1 overflow-auto">
          {year.length > 0 && (
            <div className="cm-zebra">
              {year.map((a) => (
                <Line key={`${a.kind}${a.personId}`} a={a} label={a.label} />
              ))}
            </div>
          )}
          {months.map((date) => (
            <div key={date}>
              <div className="mt-1 px-3 pt-1 text-[12px] font-bold uppercase tracking-wide text-cm-orange">{awardedMonth(date)}</div>
              <div className="cm-zebra">
                {list
                  .filter((a) => a.monthly && a.date === date)
                  .map((a) => (
                    <Line key={`${a.kind}${a.personId}`} a={a} label={a.label} />
                  ))}
              </div>
            </div>
          ))}
        </div>
      </Panel>
      <Panel title="Time da Temporada" className="w-[400px] shrink-0">
        {team.length > 0 ? <TeamPitch team={team} /> : <div className="p-3 text-[14px] text-cm-muted">Sai quando a temporada acabar.</div>}
      </Panel>
    </div>
  )
}
