type Point = { readonly x: number; readonly y: number }
type Rect = { readonly origin: Point; readonly size: { readonly width: number; readonly height: number } }

type PanelWindow = {
  readonly frame: Rect
  readonly isVisible: boolean
  styleMask: number
  level: number
  setFrameTopLeftPoint(point: Point): void
  makeKeyAndOrderFront(sender: null): void
  orderOut(sender: null): void
}

type StatusBarButton = {
  title: string
  toolTip: string
  target: unknown
  action: string
  readonly window: { readonly frame: Rect } | null
  readonly bounds: Rect
  bitmapImageRepForCachingDisplayInRect(rect: Rect): BitmapImage | null
  cacheDisplayInRectToBitmapImageRep(rect: Rect, image: BitmapImage): void
}

type BitmapImage = {
  representationUsingTypeProperties(type: number, properties: null): { writeToFileAtomically(path: string, atomically: boolean): boolean } | null
}

const pngFileType = 4

type AppKit = {
  readonly NSApplication: {
    readonly sharedApplication: {
      setActivationPolicy(policy: number): boolean
      activateIgnoringOtherApps(flag: boolean): void
    }
  }
  readonly NSStatusBar: {
    readonly systemStatusBar: { statusItemWithLength(length: number): { readonly button: StatusBarButton } }
  }
  readonly NSObject: new () => object
  readonly NativeClass: (constructor: abstract new () => object) => void
  readonly interop: { readonly types: { readonly void: unknown; readonly id: unknown } }
}

const accessoryPolicy = 1
const variableLength = -1
const titledResizable = 1 | 8
const statusWindowLevel = 25

export type StatusItem = {
  readonly setTitle: (title: string) => void
  readonly capture: (path: string) => void
}

export function attachStatusItem(window: PanelWindow): StatusItem {
  const appKit = globalThis as unknown as AppKit
  const app = appKit.NSApplication.sharedApplication
  app.setActivationPolicy(accessoryPolicy)

  const button = appKit.NSStatusBar.systemStatusBar.statusItemWithLength(variableLength).button
  button.toolTip = "System Data"

  const placeBelowButton = () => {
    const anchor = button.window?.frame
    if (anchor === undefined) return
    const x = anchor.origin.x + anchor.size.width / 2 - window.frame.size.width / 2
    window.setFrameTopLeftPoint({ x: Math.max(0, x), y: anchor.origin.y - 4 })
  }

  class StatusTarget extends appKit.NSObject {
    static ObjCExposedMethods = {
      toggle: { returns: appKit.interop.types.void, params: [appKit.interop.types.id] }
    }
    toggle(_sender: unknown) {
      if (window.isVisible) {
        window.orderOut(null)
        return
      }
      placeBelowButton()
      window.makeKeyAndOrderFront(null)
      app.activateIgnoringOtherApps(true)
    }
  }
  appKit.NativeClass(StatusTarget)
  const target = new StatusTarget()
  button.target = target
  button.action = "toggle:"

  window.styleMask = titledResizable
  window.level = statusWindowLevel
  placeBelowButton()

  return {
    setTitle: title => { button.title = title },
    capture: path => {
      const image = button.bitmapImageRepForCachingDisplayInRect(button.bounds)
      if (image === null) return
      button.cacheDisplayInRectToBitmapImageRep(button.bounds, image)
      image.representationUsingTypeProperties(pngFileType, null)?.writeToFileAtomically(path, true)
    }
  }
}
