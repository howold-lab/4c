import { useEffect, useMemo, useState } from "react";
import { ChevronLeft, ChevronRight } from "lucide-react";
import { useTranslation } from "react-i18next";
import { Button } from "../../components/ui/button";
import { LcdIcon } from "../../components/Icons";
import { DirectConnectionRow } from "./DirectConnectionRow";
import { sortDirectRelations, type DirectRelation } from "./directConnectionModel";

export const DIRECT_CONNECTIONS_PAGE_SIZE = 5;

export function DirectConnectionsList({
  relations,
  invitations,
  busy,
  onAction,
}: {
  relations: DirectRelation[];
  invitations: Record<string, string>;
  busy: boolean;
  onAction: (action: string, id: string) => Promise<boolean>;
}) {
  const { t } = useTranslation("layout");
  const [page, setPage] = useState(1);
  const sorted = useMemo(() => sortDirectRelations(relations), [relations]);
  const total = sorted.length;
  const totalPages = Math.max(1, Math.ceil(total / DIRECT_CONNECTIONS_PAGE_SIZE));
  const safePage = Math.min(page, totalPages);

  useEffect(() => {
    if (page > totalPages) setPage(totalPages);
  }, [page, totalPages]);

  const startIndex = (safePage - 1) * DIRECT_CONNECTIONS_PAGE_SIZE;
  const visible = sorted.slice(startIndex, startIndex + DIRECT_CONNECTIONS_PAGE_SIZE);
  const showPagination = total > DIRECT_CONNECTIONS_PAGE_SIZE;

  return (
    <section className="space-y-2.5" aria-label={t("direct.connectedGroups")}>
      <h3 className="flex items-center gap-1.5 text-sm font-semibold text-[var(--color-text-primary)]">
        <span>{t("direct.connectedGroups")}</span>
        <span aria-hidden="true" className="text-[var(--color-text-tertiary)]">
          ·
        </span>
        <span className="tabular-nums text-[var(--color-text-secondary)]">{total}</span>
      </h3>
      <div className="overflow-hidden">
        <ul className="min-w-0 divide-y divide-[var(--glass-border-subtle)]">
          {visible.map((relation) => (
            <DirectConnectionRow
              key={relation.id}
              relation={relation}
              invitation={invitations[relation.id]}
              busy={busy}
              onAction={onAction}
            />
          ))}
        </ul>
        {showPagination && (
          <nav
            aria-label={t("direct.connectedGroups")}
            className="flex flex-wrap items-center justify-between gap-2 border-t border-[var(--glass-border-subtle)] bg-[var(--glass-tab-bg)]/40 px-3.5 py-2 text-xs text-[var(--color-text-secondary)]"
          >
            <span className="tabular-nums">
              {t("direct.paginationRange", {
                start: startIndex + 1,
                end: startIndex + visible.length,
                total,
              })}
            </span>
            <div className="flex items-center gap-1.5">
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={safePage <= 1}
                aria-label={t("direct.prevPage")}
                className="h-7 min-h-7 gap-1 px-2 text-xs"
                onClick={() => setPage((current) => Math.max(1, Math.min(current, totalPages) - 1))}
              >
                <LcdIcon
                  icon={ChevronLeft}
                  glyph="chevron-left"
                  className="h-3.5 w-3.5"
                  aria-hidden="true"
                />
                {t("direct.prevPage")}
              </Button>
              <span className="min-w-[3.25rem] text-center font-medium tabular-nums text-[var(--color-text-primary)]">
                {safePage} / {totalPages}
              </span>
              <Button
                type="button"
                variant="outline"
                size="sm"
                disabled={safePage >= totalPages}
                aria-label={t("direct.nextPage")}
                className="h-7 min-h-7 gap-1 px-2 text-xs"
                onClick={() =>
                  setPage((current) => Math.min(totalPages, Math.min(current, totalPages) + 1))
                }
              >
                {t("direct.nextPage")}
                <LcdIcon
                  icon={ChevronRight}
                  glyph="chevron-right"
                  className="h-3.5 w-3.5"
                  aria-hidden="true"
                />
              </Button>
            </div>
          </nav>
        )}
      </div>
    </section>
  );
}
