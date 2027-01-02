import { assertNever, type LoadedAdj } from ".";
import { AdjViewerV2 } from "./v2/AdjViewerV2";
import { AdjViewerV3 } from "./v3/AdjViewerV3";

export function AdjViewer({ adj }: { adj: LoadedAdj }) {
  switch (adj.version) {
    case 2:
      return <AdjViewerV2 adjData={adj.data} />;
    case 3:
      return <AdjViewerV3 adjData={adj.data} />;
    default:
      return assertNever(adj);
  }
}
