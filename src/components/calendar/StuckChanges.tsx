import { stuckChangeText, useStuckChanges } from "../../queries/meetings";

/** Changes that Zoom or the calendar provider keeps refusing. */
export function StuckChanges() {
  const { data } = useStuckChanges();
  if (!data?.length) return null;
  return (
    <ul role="status" className="co-hairline-b max-h-28 shrink-0 overflow-y-auto px-4 py-2 text-sm text-danger" data-testid="stuck-changes">
      {data.map((change) => (
        <li key={change.id} className="break-words">{stuckChangeText(change)}</li>
      ))}
    </ul>
  );
}
