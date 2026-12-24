import "../../components/workspace/workspaceDiff.css";

/** 只读的文本差异。 */
export function WorkspaceDiff({ diff }: { diff: string }) {
  return (
    <pre
      tabIndex={0}
      className="workspace-diff max-h-96 overflow-auto overscroll-contain rounded-lg bg-[var(--diff-background-color)] py-2 text-xs leading-5 text-[var(--diff-text-color)]"
    >
      <code className="block min-w-max">
        {diff.split("\n").map((line, index) => {
          const style =
            line.startsWith("+++ ") || line.startsWith("--- ")
              ? "font-semibold"
              : line.startsWith("+")
                ? "bg-[var(--diff-code-insert-background-color)]"
                : line.startsWith("-")
                  ? "bg-[var(--diff-code-delete-background-color)]"
                  : "";
          return (
            <span className={`block px-3 ${style}`} key={index}>
              {line || " "}
            </span>
          );
        })}
      </code>
    </pre>
  );
}
