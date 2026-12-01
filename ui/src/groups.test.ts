import { expect, test } from "bun:test"
import { formatBytes, phrase } from "./groups"

test("formatBytes matches the Swift byteString shown beside it", () => {
  expect(formatBytes(8192)).toBe("8 kB")
  expect(formatBytes(528384)).toBe("528 kB")
  expect(formatBytes(1859661824)).toBe("1.86 GB")
  expect(formatBytes(199891079168)).toBe("199.89 GB")
})

test("phrase fills sequential and positional arguments", () => {
  expect(phrase({ "Delete %lld items": "Delete %lld items" }, "Delete %lld items", 3)).toBe("Delete 3 items")
  expect(phrase({ k: "%2$@ then %1$@" }, "k", "a", "b")).toBe("b then a")
  expect(phrase({}, "Missing %@", "x")).toBe("Missing x")
})
