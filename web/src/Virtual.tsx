import { useState, type ReactNode } from "react";
import { Virtuoso, VirtuosoGrid } from "react-virtuoso";

export function virtual<T>(
  items: readonly T[],
  render: (item: T, index: number) => ReactNode,
  grid = false,
) {
  if (items.length <= 40)
    return grid ? (
      <div className="grid">{items.map(render)}</div>
    ) : (
      items.map(render)
    );
  const props = {
    totalCount: items.length,
    increaseViewportBy: 500,
    itemContent: (index: number) => render(items[index], index),
  };
  return grid ? (
    <VirtuosoGrid useWindowScroll listClassName="grid" {...props} />
  ) : (
    <LongList {...props} />
  );
}

function LongList(props: {
  totalCount: number;
  itemContent: (index: number) => ReactNode;
}) {
  const [node, setNode] = useState<HTMLDivElement | null>(null);
  const parent = node?.closest<HTMLElement>(
    ".mantine-Modal-content, .tracklist, .artist-page",
  );
  return (
    <div ref={setNode} style={{ width: "100%", minWidth: 0 }}>
      {node && (
        <Virtuoso
          useWindowScroll={!parent}
          customScrollParent={parent ?? undefined}
          {...props}
          itemContent={(index) => (
            <div style={{ display: "flow-root" }}>
              {props.itemContent(index)}
            </div>
          )}
        />
      )}
    </div>
  );
}
