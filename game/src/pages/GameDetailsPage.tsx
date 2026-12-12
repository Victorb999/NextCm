import { Info } from 'lucide-react'
import { useEffect, useState } from 'react'
import type { ReactNode } from 'react'
import { api } from '../api'
import type { GameDetails } from '../bindings/GameDetails'
import { BottomBar, ErrorBox, Panel, ScreenHeader } from '../components/Screen'
import { cmDate, longDate } from '../format'
import { useEscBack, useNav } from '../nav'

// "Informações do Jogo" das Opções Jogo (5.0, item 4): o save, a data, o tempo de jogo, as
// ligas escolhidas e os treinadores. Tudo vem do core (`game_details`).

function playTime(seconds: number) {
  const days = Math.floor(seconds / 86400)
  const hours = Math.floor((seconds % 86400) / 3600)
  const minutes = Math.floor((seconds % 3600) / 60)
  return `${days} ${days === 1 ? 'dia' : 'dias'}, ${hours} ${hours === 1 ? 'hora' : 'horas'}, ${minutes} ${minutes === 1 ? 'minuto' : 'minutos'}`
}

function size(bytes: number) {
  return `${(bytes / 1024 / 1024).toFixed(1).replace('.', ',')} MB`
}

function Row({ label, children }: { label: string; children: ReactNode }) {
  return (
    <div className="flex min-h-7 items-center gap-4 px-3 py-0.5 text-[14px]">
      <span className="w-56 shrink-0 text-cm-muted">{label}</span>
      <span className="min-w-0 flex-1 text-white">{children}</span>
    </div>
  )
}

export default function GameDetailsPage() {
  const nav = useNav()
  useEscBack()
  const [data, setData] = useState<GameDetails | null>(null)
  const [error, setError] = useState<string | null>(null)
  useEffect(() => {
    api.gameDetails().then(setData, (e) => setError(String(e)))
  }, [])
  const saved = data?.savedAt ? new Date(data.savedAt * 1000) : null
  return (
    <div className="flex h-full flex-col">
      <ScreenHeader icon={<Info size={22} />} eyebrow={data?.name} title="Informações do Jogo" />
      <ErrorBox className="mx-2 mb-2">{error}</ErrorBox>
      {data && (
        <div className="mx-2 mb-1 flex min-h-0 flex-1 flex-col gap-2 overflow-auto">
          <Panel title="Jogo" className="shrink-0">
            <div className="cm-zebra">
              <Row label="Nome do jogo">{data.name}</Row>
              <Row label="Arquivo">{data.file}</Row>
              <Row label="Última gravação">
                {saved
                  ? `${cmDate(saved.toISOString().slice(0, 10))} às ${saved.toLocaleTimeString('pt-BR', { hour: '2-digit', minute: '2-digit' })}`
                  : '-'}
              </Row>
              <Row label="Versão">
                NextCM {__APP_VERSION__} (save formato {data.saveVersion})
              </Row>
              <Row label="Data no jogo">
                {longDate(data.date)} {data.date.slice(0, 4)}
              </Row>
              <Row label="Tempo de jogo">{playTime(data.playSeconds)}</Row>
              <Row label="Tamanho do banco de dados">{size(data.sizeBytes)}</Row>
            </div>
          </Panel>
          <Panel title="Ligas" className="shrink-0">
            <div className="cm-zebra">
              {data.leagues.map((l) => (
                <Row key={l.label} label={l.label}>
                  {l.value}
                </Row>
              ))}
            </div>
          </Panel>
          <Panel title="Treinadores" className="shrink-0">
            <div className="cm-zebra">
              {data.managers.map((m) => (
                <Row key={m.label} label={m.label}>
                  {m.value}
                </Row>
              ))}
            </div>
          </Panel>
        </div>
      )}
      <BottomBar onLeft={nav.canBack ? nav.back : undefined} onRight={nav.canForward ? nav.forward : undefined} />
    </div>
  )
}
