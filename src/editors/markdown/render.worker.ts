import type { Heading, MarkdownBlock } from './renderCore'
import { renderMarkdownCore } from './renderCore'

export interface WorkerRenderRequest {
  id: number
  source: string
}

export interface WorkerRenderResponse {
  id: number
  blocks: MarkdownBlock[]
  headings: Heading[]
  minHeadingLevel: number
}

self.onmessage = (event: MessageEvent<WorkerRenderRequest>) => {
  const { id, source } = event.data
  const { blocks, headings, minHeadingLevel } = renderMarkdownCore(source)
  const response: WorkerRenderResponse = { id, blocks, headings, minHeadingLevel }
  self.postMessage(response)
}
