// Protections tab (ADJ v3 only): every protection of every measurement, one per row.
import { ChevronDown, ExternalLink } from "@hyperloopupv/frontend-kit/icons";
import { cn } from "@hyperloopupv/frontend-kit/lib";
import { Fragment, useMemo, useRef, useState, type ReactNode } from "react";
import type { BoardMeta, JumpToMeasurement, MeasurementMeta, ProtectionMeta } from "../v2/AdjViewerTabs";
import {
  BoardChip,
  EmptyState,
  Highlight,
  ResultCount,
  SearchInput,
  SeverityBadge,
  SeverityDot,
  SortableHeader,
  type SortDir,
} from "../v2/ui";
import { useKeyboardSearch } from "../v2/useKeyboardSearch";

type Severity = ProtectionMeta["severity"];
type SortKey = "board" | "measurement" | "type" | "severity" | "time" | "packetId";

const SEVERITIES: Severity[] = ["fault", "warning"];

interface ProtectionRow {
  key: string;
  board: string;
  measurement: MeasurementMeta;
  protection: ProtectionMeta;
}

function buildRows(boards: BoardMeta[]): ProtectionRow[] {
  return boards.flatMap((b) =>
    b.measurements.flatMap((m) =>
      (m.protections ?? []).map((p) => ({
        key: `${b.name}/${m.id}/${p.position}`,
        board: b.name,
        measurement: m,
        protection: p,
      })),
    ),
  );
}

function sortValue(r: ProtectionRow, key: SortKey): string | number {
  switch (key) {
    case "board": return r.board;
    case "measurement": return r.measurement.name;
    case "type": return r.protection.type;
    case "severity": return r.protection.severity;
    case "time": return r.protection.timeSeconds;
    case "packetId": return r.protection.packetId ?? Infinity;
  }
}

function countBy(rows: ProtectionRow[], key: (r: ProtectionRow) => string): Map<string, number> {
  const counts = new Map<string, number>();
  for (const r of rows) counts.set(key(r), (counts.get(key(r)) ?? 0) + 1);
  return counts;
}

function toggled<T>(set: Set<T>, value: T): Set<T> {
  const next = new Set(set);
  if (!next.delete(value)) next.add(value);
  return next;
}

function exportProtectionsCSV(rows: ProtectionRow[]) {
  const cell = (v: string | number | undefined) => `"${String(v ?? "").replace(/"/g, '""')}"`;
  const header = ["Board", "Measurement", "Alias", "Measurement ID", "Position", "Type", "Limit", "Severity", "Time", "Packet ID", "Message"];
  const lines = rows.map(({ board, measurement: m, protection: p }) =>
    [board, m.name, m.id, m.numericId, p.position, p.type, p.limit, p.severity, p.time, p.packetId, p.message].map(cell).join(","),
  );
  const url = URL.createObjectURL(new Blob([[header.join(","), ...lines].join("\n")], { type: "text/csv" }));
  const a = document.createElement("a");
  a.href = url;
  a.download = "protections.csv";
  a.click();
  URL.revokeObjectURL(url);
}

function FilterChip({
  label,
  count,
  active,
  dot,
  onClick,
}: {
  label: string;
  count: number;
  active: boolean;
  dot?: ReactNode;
  onClick: () => void;
}) {
  return (
    <button
      type="button"
      onClick={onClick}
      aria-pressed={active}
      className={cn(
        "inline-flex items-center gap-1.5 rounded-full border px-2 py-0.5 text-[10px] font-medium transition-all",
        active
          ? "border-primary/40 bg-primary/10 text-foreground"
          : "border-border text-muted-foreground opacity-60 hover:opacity-90",
      )}
    >
      {dot}
      {label}
      <span className="tabular-nums opacity-70">{count}</span>
    </button>
  );
}

export function ProtectionsTab({
  boards,
  onJumpToMeasurement,
}: {
  boards: BoardMeta[];
  onJumpToMeasurement: JumpToMeasurement;
}) {
  const [query, setQuery] = useState("");
  const [activeBoards, setActiveBoards] = useState<Set<string>>(new Set());
  const [activeTypes, setActiveTypes] = useState<Set<string>>(new Set());
  const [activeSeverities, setActiveSeverities] = useState<Set<Severity>>(new Set());
  const [sortKey, setSortKey] = useState<SortKey>("board");
  const [sortDir, setSortDir] = useState<SortDir>("asc");
  const [expanded, setExpanded] = useState<string | null>(null);
  const inputRef = useRef<HTMLInputElement>(null);
  useKeyboardSearch(inputRef);

  const rows = useMemo(() => buildRows(boards), [boards]);
  const boardCounts = useMemo(() => countBy(rows, (r) => r.board), [rows]);
  const typeCounts = useMemo(() => countBy(rows, (r) => r.protection.type), [rows]);
  const severityCounts = useMemo(() => countBy(rows, (r) => r.protection.severity), [rows]);

  const q = query.trim().toLowerCase();

  const filtered = useMemo(
    () =>
      rows
        .filter(({ board, measurement: m, protection: p }) => {
          if (activeBoards.size > 0 && !activeBoards.has(board)) return false;
          if (activeTypes.size > 0 && !activeTypes.has(p.type)) return false;
          if (activeSeverities.size > 0 && !activeSeverities.has(p.severity)) return false;
          if (!q) return true;
          return [board, m.name, m.id, m.numericId, p.type, p.limit, p.severity, p.time, p.packetId]
            .join(" ")
            .toLowerCase()
            .includes(q);
        })
        // Array.sort is stable, so ties keep the ADJ order.
        .sort((a, b) => {
          const va = sortValue(a, sortKey);
          const vb = sortValue(b, sortKey);
          const cmp = typeof va === "number" && typeof vb === "number" ? (va === vb ? 0 : va < vb ? -1 : 1) : String(va).localeCompare(String(vb));
          return sortDir === "asc" ? cmp : -cmp;
        }),
    [rows, activeBoards, activeTypes, activeSeverities, q, sortKey, sortDir],
  );

  const handleSort = (col: SortKey) => {
    if (sortKey === col) setSortDir((d) => (d === "asc" ? "desc" : "asc"));
    else { setSortKey(col); setSortDir("asc"); }
  };

  if (rows.length === 0) return <EmptyState text="This ADJ doesn't define any protections." />;

  const hasFilters = activeBoards.size > 0 || activeTypes.size > 0 || activeSeverities.size > 0;

  return (
    <div className="flex h-full flex-col gap-2">
      <div className="flex items-center gap-2">
        <SearchInput value={query} onChange={setQuery} placeholder="Search measurement, type, limit, ID… ( / )" inputRef={inputRef} />
        <ResultCount n={filtered.length} total={rows.length} />
        <button
          type="button"
          onClick={() => exportProtectionsCSV(filtered)}
          className="text-muted-foreground hover:text-foreground shrink-0 text-[11px] underline underline-offset-2 transition-colors"
        >
          CSV
        </button>
      </div>

      <div className="flex flex-wrap items-center gap-1.5">
        {[...boardCounts.keys()].map((name) => (
          <BoardChip key={name} name={name} active={activeBoards.has(name)} onClick={() => setActiveBoards((s) => toggled(s, name))} />
        ))}
        <span className="bg-border mx-1 h-4 w-px" aria-hidden />
        {[...typeCounts].sort(([a], [b]) => a.localeCompare(b)).map(([type, count]) => (
          <FilterChip key={type} label={type} count={count} active={activeTypes.has(type)} onClick={() => setActiveTypes((s) => toggled(s, type))} />
        ))}
        <span className="bg-border mx-1 h-4 w-px" aria-hidden />
        {SEVERITIES.filter((s) => severityCounts.has(s)).map((severity) => (
          <FilterChip
            key={severity}
            label={severity}
            dot={<SeverityDot severity={severity} />}
            count={severityCounts.get(severity) ?? 0}
            active={activeSeverities.has(severity)}
            onClick={() => setActiveSeverities((s) => toggled(s, severity))}
          />
        ))}
        {hasFilters && (
          <button
            type="button"
            onClick={() => { setActiveBoards(new Set()); setActiveTypes(new Set()); setActiveSeverities(new Set()); }}
            className="text-muted-foreground hover:text-destructive ml-1 text-[10px] underline underline-offset-2"
          >
            clear filters
          </button>
        )}
      </div>

      <div className="flex-1 overflow-auto pr-1">
        <table className="w-full min-w-[46rem] text-xs">
          <thead className="sticky top-0 z-10 shadow-sm">
            <tr className="border-b">
              <SortableHeader label="Board" col="board" sortKey={sortKey} sortDir={sortDir} onSort={handleSort} />
              <SortableHeader label="Measurement" col="measurement" sortKey={sortKey} sortDir={sortDir} onSort={handleSort} />
              <SortableHeader label="Type" col="type" sortKey={sortKey} sortDir={sortDir} onSort={handleSort} />
              <th className="bg-background text-muted-foreground pb-2 pr-3 text-left text-[10px] font-semibold uppercase tracking-wider">
                Limit
              </th>
              <SortableHeader label="Severity" col="severity" sortKey={sortKey} sortDir={sortDir} onSort={handleSort} />
              <SortableHeader label="Time" col="time" sortKey={sortKey} sortDir={sortDir} onSort={handleSort} />
              <SortableHeader label="Packet ID" col="packetId" sortKey={sortKey} sortDir={sortDir} onSort={handleSort} />
            </tr>
          </thead>
          <tbody>
            {filtered.map(({ key, board, measurement: m, protection: p }) => {
              const isOpen = expanded === key;
              return (
                <Fragment key={key}>
                  <tr
                    onClick={() => setExpanded(isOpen ? null : key)}
                    className={cn("hover:bg-muted/30 cursor-pointer border-b align-top transition-colors", isOpen && "bg-muted/20")}
                  >
                    <td className="text-muted-foreground py-2 pr-3 font-mono">
                      <Highlight text={board} query={q} />
                    </td>
                    <td className="py-2 pr-3">
                      <div className="font-medium"><Highlight text={m.name} query={q} /></div>
                      <div className="text-muted-foreground font-mono text-[10px]"><Highlight text={m.id} query={q} /></div>
                    </td>
                    <td className="py-2 pr-3"><Highlight text={p.type} query={q} /></td>
                    <td className="py-2 pr-3 tabular-nums"><Highlight text={p.limit} query={q} /></td>
                    <td className="py-2 pr-3"><SeverityBadge severity={p.severity} /></td>
                    <td className="py-2 pr-3 tabular-nums">
                      {p.time ?? <span className="text-muted-foreground">—</span>}
                    </td>
                    <td className="py-2 tabular-nums">
                      <span className="inline-flex items-center gap-1">
                        {p.packetId != null ? <Highlight text={String(p.packetId)} query={q} /> : <span className="text-muted-foreground">—</span>}
                        <ChevronDown className={cn("text-muted-foreground size-3 transition-transform", isOpen && "rotate-180")} />
                      </span>
                    </td>
                  </tr>
                  {isOpen && (
                    <tr className="bg-muted/10 border-b">
                      <td colSpan={7} className="px-3 pb-3 pt-1 text-[11px]">
                        <dl className="text-muted-foreground space-y-1">
                          <div>
                            <dt className="inline">Message: </dt>
                            <dd className="text-foreground inline">
                              {p.message ?? `"${p.type}" isn't declared in protectionTypes, so it has no message.`}
                            </dd>
                          </div>
                          {p.packetId != null && (
                            <div>
                              <dt className="inline">Packet ID: </dt>
                              <dd className="inline tabular-nums">
                                <span className="text-foreground">{p.packetId}</span>
                                {` = protection ${p.position} of measurement ${m.numericId}`}
                              </dd>
                            </div>
                          )}
                        </dl>
                        <button
                          type="button"
                          onClick={() => onJumpToMeasurement(board, m)}
                          className="text-primary mt-2 inline-flex items-center gap-1 text-[10px] hover:underline"
                        >
                          View measurement <ExternalLink className="size-2.5" />
                        </button>
                      </td>
                    </tr>
                  )}
                </Fragment>
              );
            })}
          </tbody>
        </table>
        {filtered.length === 0 && <EmptyState text="No protections match the current filters." />}
      </div>
    </div>
  );
}
