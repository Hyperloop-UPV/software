// The active view mode is the route, not store state: each mode has its own
// page, and the sidebar and header adapt to whichever one is on screen.
import { useLocation } from "react-router";

export type ViewMode = "comparator" | "normal" | "simple";

export function useViewMode(): ViewMode {
  const { pathname } = useLocation();
  if (pathname.startsWith("/comparator")) return "comparator";
  return pathname.startsWith("/simple") ? "simple" : "normal";
}
