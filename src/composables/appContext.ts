import { inject, provide, type InjectionKey } from 'vue'

import { useActivityTask } from './useActivityTask'
import { useAppCore } from './useAppCore'
import { useCalibration } from './useCalibration'
import { useDevice } from './useDevice'
import { usePreview } from './usePreview'
import { useScreen } from './useScreen'

// One instance per mounted App: every panel shares the same device, frame and task state.
function createAppContext() {
  const core = useAppCore()
  const screen = useScreen(core, () => task.resetRecognition())
  const task = useActivityTask(core, screen)
  const preview = usePreview(core, screen, (state) => device.applyState(state))
  const device = useDevice(core, screen, task, preview)
  const calibration = useCalibration(core, screen, task)
  return { core, screen, task, preview, device, calibration }
}

type AppContext = ReturnType<typeof createAppContext>

const appContextKey: InjectionKey<AppContext> = Symbol('appContext')

export function provideAppContext() {
  const context = createAppContext()
  provide(appContextKey, context)
  return context
}

export function useAppContext() {
  const context = inject(appContextKey)
  if (!context) throw new Error('useAppContext() must be called under App.vue')
  return context
}
