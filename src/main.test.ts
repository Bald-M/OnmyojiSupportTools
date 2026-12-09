import { expect, it, vi } from 'vitest'

const reportFrontendError = vi.hoisted(() => vi.fn())
const app = vi.hoisted(() => ({ config: { errorHandler: undefined as undefined | ((error: unknown) => void) }, mount: vi.fn() }))
vi.mock('vue', () => ({ createApp: () => app }))
vi.mock('./App.vue', () => ({ default: {} }))
vi.mock('./lib/device', () => ({ reportFrontendError }))

it('reports unhandled Vue and browser errors without their messages', async () => {
  const consoleError = vi.spyOn(console, 'error').mockImplementation(() => {})
  await import('./main')
  const vueError = new Error('render failed')
  app.config.errorHandler?.(vueError)
  expect(consoleError).toHaveBeenCalledWith(vueError)
  window.dispatchEvent(new Event('error'))
  window.dispatchEvent(new Event('unhandledrejection'))
  expect(reportFrontendError.mock.calls).toEqual([
    ['FRONTEND_UNHANDLED'], ['FRONTEND_UNHANDLED'], ['FRONTEND_REJECTION'],
  ])
})
