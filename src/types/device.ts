export type AdbSource = 'bundled' | 'saved' | 'muMu12' | 'ldPlayer9' | 'path' | 'manual'
export type DeviceStatus = 'online' | 'offline' | 'unauthorized' | 'unknown'

export interface AdbCandidate {
  path: string
  source: AdbSource
  version: string
}

export interface DeviceSummary {
  serial: string
  displayName: string
  model: string | null
  status: DeviceStatus
  transport: string | null
}

export interface ConnectEndpoint {
  host: string
  port: number
}

export interface Point {
  x: number
  y: number
}

export type ClickTarget =
  | { kind: 'point'; x: number; y: number }
  | { kind: 'rect'; left: number; top: number; width: number; height: number }

export interface ClickSettings {
  delayMinimumMs: number
  delayMaximumMs: number
  pointRadius: number
  pressMinimumMs: number
  pressMaximumMs: number
}

export type ActivityKind = 'generic' | 'realmRaid' | 'hardExploration'
export type PageState = 'activityEntry' | 'stageEntry' | 'challenge' | 'opponent' | 'battleReady' | 'battling' | 'reward' | 'defeat' | 'returnChallenge' | 'chapterEntry' | 'chapterMap'
export type TaskStatus = 'idle' | 'navigating' | 'ready' | 'starting' | 'battling' | 'rewarding' | 'paused' | 'completed' | 'failed'
export interface ActivityRect { left: number; top: number; width: number; height: number }
export interface VisualFeature { region: ActivityRect; signature: number[] }
export interface FeatureAction { features: VisualFeature[]; action: ActivityRect | null }
export interface RealmRaidOpponent { availableFeatures: VisualFeature[]; action: ActivityRect; detail?: FeatureAction | null }
export type PageRef = { kind: 'state'; value: PageState } | { kind: 'custom'; value: string }
export type PopupScope = PageRef | { kind: 'afterRaidRefresh' }
export type TimingOverride = { minimumMs: number; maximumMs: number } | null
export interface NavigationPage { id: string; name: string; features: VisualFeature[] }
export interface NavigationEdge { from: PageRef; to: PageRef; action: ActivityRect; clickDelay: TimingOverride; pressDuration: TimingOverride }
export interface StateProfile { state: PageState; features: VisualFeature[]; action: ActivityRect | null; clickDelay: { minimumMs: number; maximumMs: number } | null; pressDuration: { minimumMs: number; maximumMs: number } | null; requireStable: boolean }
export interface ActivityConfig {
  version: number
  id: string
  name: string
  kind: ActivityKind
  frame: { width: number; height: number; orientation: 'landscape' | 'portrait' }
  states: StateProfile[]
  knownPopups: { name: string; features: VisualFeature[]; closeAction: ActivityRect; clickDelay: { minimumMs: number; maximumMs: number } | null; pressDuration: { minimumMs: number; maximumMs: number } | null; page: PopupScope | null }[]
  matching: { threshold: number; minimumMargin: number }
  clickDelay: { minimumMs: number; maximumMs: number }
  pressDuration: { minimumMs: number; maximumMs: number }
  realmRaid: {
    opponents: RealmRaidOpponent[]
    refresh: FeatureAction
    progressRewards: FeatureAction[]
    failureLimit: number
    pauseConditions: { name: string; features: VisualFeature[] }[]
  } | null
  exploration: {
    chapterEntry: VisualFeature[]
    chapterRequirements: VisualFeature[]
    targets: { features: VisualFeature[]; action: ActivityRect }[]
    pauseConditions: { name: string; features: VisualFeature[] }[]
    markers: { name: string; feature: VisualFeature }[]
    searchArea: ActivityRect | null
    chapterEnd: FeatureAction | null
    failureLimit: number
  } | null
  ticketGauge?: TicketGaugeConfig | null
  navigation: { pages: NavigationPage[]; edges: NavigationEdge[] }
}
export interface TicketGaugeSource {
  name: string
  pageFeatures: VisualFeature[]
  anchorFeatures: VisualFeature[]
  full: VisualFeature | null
  oneBelowFull: VisualFeature | null
  otherCounts: VisualFeature[]
}
export interface TicketGaugeConfig { sources: TicketGaugeSource[] }
export type TicketVerdict = 'notFull' | 'full' | 'unknown'
export type TicketUnknownReason = 'frameMismatch' | 'pageUnknown' | 'pageAmbiguous' | 'notCalibrated' | 'occluded' | 'lowConfidence' | 'unstable' | 'awaitingConfirmation'
export interface TicketGaugeReading {
  verdict: TicketVerdict
  reason: TicketUnknownReason | null
  source: string | null
  matchesOneBelowFull: boolean
  fullDistance: number | null
  oneBelowDistance: number | null
  referenceGap: number | null
  deviceSerial: string
  frameCapturedAt: number
  expiresAt: number
  switchAllowed: boolean
}
export type SafeAction =
  | { kind: 'page'; value: PageState }
  | { kind: 'realmRaidOpponent'; value: number }
  | { kind: 'realmRaidRefresh' }
  | { kind: 'realmRaidProgressReward'; value: number }
  | { kind: 'explorationChapter' }
  | { kind: 'explorationTarget'; value: number }
  | { kind: 'explorationMarker'; value: number }
  | { kind: 'explorationChapterEnd' }
  | { kind: 'explorationLeave' }
  | { kind: 'navigation'; value: PageRef }
export interface ActivitySession {
  configId: string; status: TaskStatus; currentState: PageState | null; currentPage: PageRef | null
  navigation: { from: PageRef; expected: PageRef; steps: number } | null; targetRuns: number
  completedRuns: number; nextOpponentIndex: number; attemptedOpponents: number[]; failedOpponents: number[]; consecutiveFailures: number; retryCount: number; pauseReason: { code: string; message: string } | null; lastSafeAction: SafeAction | null
  lastEvent: { kind: string; detail: string } | null
  returnTo?: PageState | null
  farmingLoop?: FarmingLoop | null
}
export type LoopPhase = 'exploration' | 'realmRaid'
/** Hard exploration alternating with realm raid; finished phases' counts are added here. */
export interface FarmingLoop {
  explorationConfigId: string; raidConfigId: string; phase: LoopPhase
  explorationTarget: number; raidRunsPerRound: number; maxMinutes: number
  explorationRuns: number; raidRuns: number; raidRounds: number; ticketVerdict: TicketVerdict | null
}
export interface RecognitionResult {
  matchedPage: PageRef | null
  matchedState: PageState | null
  scores: { page: PageRef; score: number }[]
  reason: string | null
  explorationPreview?: { label: string; region: ActivityRect | null } | null
}

export interface FrameSummary {
  width: number
  height: number
  deviceSerial: string
  capturedAt: number
}

export interface TapReceipt {
  deviceSerial: string
  target: ClickTarget
  delayMs: number
  finalPoint: Point
  pressDurationMs: number
  completedAt: number
}

export interface AppState {
  adbCandidates: AdbCandidate[]
  selectedAdb: AdbCandidate | null
  devices: DeviceSummary[]
  activeDeviceSerial: string | null
  lastFrame: FrameSummary | null
  lastEndpoint: ConnectEndpoint | null
  previewDeviceSerial: string | null
  clickSettings: ClickSettings
  activityConfigs: ActivityConfig[]
  activitySession: ActivitySession
  deviceDiscoveryWarnings: string[]
  notification: NotificationState
}

export type SmtpSecurity = 'tls' | 'startTls'

export interface NotificationSettings {
  enabled: boolean
  smtpHost: string
  smtpPort: number
  security: SmtpSecurity
  /** Login account, also used as the sender address. */
  username: string
  recipient: string
  delayMinutes: number
}

export interface NotificationResult {
  success: boolean
  message: string
  atMs: number
}

export interface NotificationState {
  settings: NotificationSettings
  /** Whether an SMTP authorization code is stored; the code itself never reaches the frontend. */
  hasPassword: boolean
  lastResult: NotificationResult | null
}

/** Test-only preview fault from the `ONMYOJI_PREVIEW_FAULT` environment variable. */
export type PreviewFault = 'no-webcodecs' | 'decode-error'

export interface AppError {
  code: string
  message: string
  recovery?: string | null
}

export type ChecklistGroup = 'required' | 'optional' | 'farmingLoop'
export type ChecklistStatus = 'done' | 'missing' | 'notSet'

export interface ChecklistItem {
  group: ChecklistGroup
  status: ChecklistStatus
  title: string
  page: PageState | null
  opponent: number | null
  missing: string[]
  note: string | null
}
