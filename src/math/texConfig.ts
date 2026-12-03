// Shared MathJax TeX input configuration and lite adaptor for SVG preview rendering and OMML conversion.
import { TeX } from 'mathjax-full/js/input/tex.js'
import { AllPackages } from 'mathjax-full/js/input/tex/AllPackages.js'
import { liteAdaptor } from 'mathjax-full/js/adaptors/liteAdaptor.js'
import { RegisterHTMLHandler } from 'mathjax-full/js/handlers/html.js'

let sharedAdaptor: ReturnType<typeof liteAdaptor> | null = null

export function getMathJaxAdaptor() {
  if (!sharedAdaptor) {
    sharedAdaptor = liteAdaptor()
    RegisterHTMLHandler(sharedAdaptor)
  }
  return sharedAdaptor
}

const TEX_PACKAGES = AllPackages.filter((pkg: string) => pkg !== 'bussproofs')

export function createTeXInput() {
  return new TeX({
    packages: TEX_PACKAGES,
    formatError: (_jax: unknown, err: Error) => {
      throw err
    },
  })
}
