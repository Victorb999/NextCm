import { useMemo, useState } from 'react'
import type { ReactNode } from 'react'
import type { NationOption } from '../../bindings/NationOption'
import type { NationProfile } from '../../bindings/NationProfile'
import CascadeMenu, { type MenuNode } from '../../components/CascadeMenu'
import NationFlag from '../../components/NationFlag'
import PickList, { type PickGroup } from '../../components/PickList'
import { EXPERIENCES, LICENSES } from '../../format'
import ClubCard from './ClubCard'

// Passo 2 do Novo Jogo, como o "New User" do FM08: os dados do treinador em cima e, em baixo, os
// clubes de uma nação escolhida à esquerda e a ficha do clube à direita.

export type ManagerForm = {
  firstName: string
  lastName: string
  birth: string
  nationId: number | null
  license: number
  experience: number
  favouriteClub: number | null
}

const FIELD = 'cm-field h-7 min-w-0 flex-1 text-[15px]'

/** Máscara dd.mm.aaaa: só dígitos, com os pontos postos sozinhos. */
function maskDate(text: string): string {
  const d = text.replace(/\D/g, '').slice(0, 8)
  return [d.slice(0, 2), d.slice(2, 4), d.slice(4)].filter(Boolean).join('.')
}

function Field({ label, children }: { label: string; children: ReactNode }) {
  return (
    <label className="flex min-w-0 items-center gap-3">
      <span className="w-36 shrink-0 text-[14px] text-cm-dlgtext">{label}</span>
      {children}
    </label>
  )
}

export default function ManagerStep({
  form,
  onForm,
  nations,
  playable,
  profiles,
  clubNation,
  onClubNation,
  club,
  onClub,
  onStart,
}: {
  form: ManagerForm
  onForm: (patch: Partial<ManagerForm>) => void
  nations: NationOption[]
  /** As nações escolhidas no passo 1 (só nelas se pode treinar). */
  playable: number[]
  /** Os clubes de cada nação escolhida. */
  profiles: Map<number, NationProfile>
  clubNation: number | null
  onClubNation: (id: number) => void
  club: number | null
  onClub: (id: number) => void
  onStart: (id: number) => void
}) {
  const nation = clubNation === null ? undefined : profiles.get(clubNation)

  // Clubes por divisão, como na tela da nação (só as ligas com calendário, o core diz)
  const groups: PickGroup[] = useMemo(() => {
    const map = new Map<string, PickGroup>()
    for (const c of nation?.clubs.filter((c) => c.playable) ?? []) {
      const key = c.division ?? 'Sem divisão'
      if (!map.has(key)) map.set(key, { title: key, items: [] })
      map.get(key)!.items.push({ id: c.club.id, label: c.club.shortName })
    }
    return [...map.values()]
  }, [nation])

  // O Clube do Coração num menu País › Divisão › Clube (um <select> com todos os clubes não se usa)
  const [heartMenu, setHeartMenu] = useState<{ x: number; y: number } | null>(null)
  const heartName = useMemo(() => {
    for (const p of profiles.values()) {
      const c = p.clubs.find((c) => c.club.id === form.favouriteClub)
      if (c) return c.club.shortName
    }
    return undefined
  }, [profiles, form.favouriteClub])
  const heartItems: MenuNode[] = useMemo(() => {
    const pick = (id: number | null) => () => onForm({ favouriteClub: id })
    const byNation: MenuNode[] = playable.flatMap((id) => {
      const p = profiles.get(id)
      if (!p) return []
      const divisions = new Map<string, MenuNode[]>()
      // As divisões na ordem da lista "Escolher Clube"; os clubes de cada uma por nome
      for (const c of p.clubs) {
        if (!c.division) continue
        if (!divisions.has(c.division)) divisions.set(c.division, [])
        divisions.get(c.division)!.push({ label: c.club.shortName, onSelect: pick(c.club.id) })
      }
      const byName = (a: MenuNode, b: MenuNode) => (a === 'separator' || b === 'separator' ? 0 : a.label.localeCompare(b.label))
      return [{ label: p.name, children: [...divisions].map(([label, children]) => ({ label, children: children.sort(byName) })) }]
    })
    return [{ label: 'Nenhum', onSelect: pick(null) }, 'separator', ...byNation]
  }, [playable, profiles, onForm])

  const random = () => {
    const all = nation?.clubs.filter((c) => c.division) ?? []
    const pick = all[Math.floor(Math.random() * all.length)]
    if (pick) onClub(pick.club.id)
  }

  return (
    <div className="flex h-full min-h-0 flex-col gap-3">
      <div className="shrink-0 rounded bg-black/40 px-3 pb-3 pt-2">
        <div className="pb-2 font-mono text-[12px] font-bold uppercase tracking-[0.12em] text-cm-orange">Treinador</div>
        {/* Coluna a coluna (`grid-flow-col`): o Tab desce Nome → Sobrenome → Data antes de passar à direita */}
        <div className="grid grid-flow-col grid-cols-3 grid-rows-3 gap-x-6 gap-y-2">
          <Field label="Nome">
            <input autoFocus className={FIELD} value={form.firstName} onChange={(e) => onForm({ firstName: e.target.value })} />
          </Field>
          <Field label="Sobrenome">
            <input className={FIELD} value={form.lastName} onChange={(e) => onForm({ lastName: e.target.value })} />
          </Field>
          <Field label="Data de Nascimento">
            <input
              className={FIELD}
              placeholder="dd.mm.aaaa"
              inputMode="numeric"
              maxLength={10}
              value={form.birth}
              onChange={(e) => onForm({ birth: maskDate(e.target.value) })}
            />
          </Field>
          <Field label="Nacionalidade">
            <NationFlag name={nations.find((n) => n.id === form.nationId)?.name} className="text-[15px]" />
            <select className={FIELD} value={form.nationId ?? ''} onChange={(e) => onForm({ nationId: Number(e.target.value) })}>
              {nations.map((n) => (
                <option key={n.id} value={n.id}>
                  {n.name}
                </option>
              ))}
            </select>
          </Field>
          <Field label="Qualificações">
            <select className={FIELD} value={form.license} onChange={(e) => onForm({ license: Number(e.target.value) })}>
              {LICENSES.map((l, i) => (
                <option key={l} value={i}>
                  {l}
                </option>
              ))}
            </select>
          </Field>
          <span />
          <Field label="Experiência Passada">
            <select className={FIELD} value={form.experience} onChange={(e) => onForm({ experience: Number(e.target.value) })}>
              {EXPERIENCES.map((l, i) => (
                <option key={l} value={i}>
                  {l}
                </option>
              ))}
            </select>
          </Field>
          <Field label="Clube do Coração">
            <button
              data-menu-anchor
              className={`${FIELD} text-left`}
              onClick={(e) => {
                const r = e.currentTarget.getBoundingClientRect()
                setHeartMenu(heartMenu ? null : { x: r.left, y: r.bottom })
              }}
            >
              {heartName ?? 'Nenhum'}
            </button>
          </Field>
        </div>
      </div>

      {heartMenu && <CascadeMenu items={heartItems} x={heartMenu.x} y={heartMenu.y} onClose={() => setHeartMenu(null)} />}

      <div className="flex min-h-0 flex-1 gap-3">
        <div className="flex min-h-0 w-[46%] flex-col rounded bg-black/40">
          <div className="flex shrink-0 items-center gap-2 px-3 pb-1 pt-2">
            <span className="font-mono text-[12px] font-bold uppercase tracking-[0.12em] text-cm-orange">Escolher Clube</span>
            <NationFlag name={nations.find((n) => n.id === clubNation)?.name} className="ml-auto text-[15px]" />
            <select
              className="cm-field h-7 w-44 text-[15px]"
              value={clubNation ?? ''}
              onChange={(e) => onClubNation(Number(e.target.value))}
            >
              {playable.map((id) => (
                <option key={id} value={id}>
                  {nations.find((n) => n.id === id)?.name ?? id}
                </option>
              ))}
            </select>
            <button className="cm-purple h-7 w-28" onClick={random}>
              Aleatório
            </button>
          </div>
          {nation && (
            <PickList
              key={nation.id}
              groups={groups}
              selectedId={club ?? undefined}
              onSelect={(c) => onClub(c.id)}
              onOpen={(c) => onStart(c.id)}
              empty="Nenhum clube com liga nesta nação."
            />
          )}
        </div>
        <div className="flex min-h-0 flex-1 flex-col overflow-auto rounded bg-black/40 p-2">
          <ClubCard id={club} />
        </div>
      </div>
    </div>
  )
}
