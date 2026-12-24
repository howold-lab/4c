import { useId, useState } from "react";
import { useTranslation } from "react-i18next";
import { Bot, FolderSync, MessagesSquare, Users } from "lucide-react";
import { Button } from "../../components/ui/button";
import { Input } from "../../components/ui/input";
import { isInvitation } from "./sharedGroupApi";

const POINTS = [
  { key: "chat", icon: MessagesSquare },
  { key: "agents", icon: Bot },
  { key: "files", icon: FolderSync },
] as const;

/** 尚未共享时的引导：说明共享后得到什么，再填名字开始共享。 */
export function SharedGroupIntro({
  busy,
  error,
  onShare,
}: {
  busy: boolean;
  error: string;
  onShare: (name: string) => void;
}) {
  const { t } = useTranslation("layout");
  const [name, setName] = useState("");
  const nameId = useId();
  const pastedKey = isInvitation(name);
  const share = () => {
    if (!busy && !pastedKey) onShare(name);
  };

  return (
    <div className="@container flex min-h-full flex-1 flex-col pt-2 pb-8 motion-safe:animate-fade-in">
      {/* 宽画布下采用左右均衡引导：左侧为主操作表单，右侧列出共享后的三项协作边界；my-auto 避免矮屏溢出时顶部裁切 */}
      <div className="mx-auto my-auto grid w-full max-w-5xl items-center gap-8 @[46rem]:grid-cols-[minmax(0,1.05fr)_minmax(18rem,0.95fr)] @[46rem]:gap-12">
        <div className="min-w-0 space-y-6">
          <div className="space-y-3">
            <span
              aria-hidden="true"
              className="grid h-11 w-11 place-items-center rounded-2xl bg-[var(--glass-tab-bg)] text-[var(--color-text-primary)]"
            >
              <Users size={21} />
            </span>
            <div className="space-y-1.5">
              <h3 className="text-xl font-semibold tracking-[-0.02em] text-[var(--color-text-primary)]">
                {t("shared.introTitle")}
              </h3>
              <p className="text-sm leading-relaxed text-[var(--color-text-secondary)]">
                {t("shared.intro")}
              </p>
            </div>
          </div>

          <form
            className="space-y-2"
            onSubmit={(event) => {
              event.preventDefault();
              share();
            }}
          >
            <label
              htmlFor={nameId}
              className="block text-xs font-medium text-[var(--color-text-secondary)]"
            >
              {t("shared.yourName")}
            </label>
            <div className="flex flex-col gap-2 sm:flex-row">
              <Input
                id={nameId}
                className="sm:flex-1"
                value={name}
                onChange={(event) => setName(event.target.value)}
                placeholder={t("shared.yourNamePlaceholder")}
              />
              <Button type="submit" className="shrink-0 px-5" disabled={busy || pastedKey}>
                {t(busy ? "shared.sharing" : "shared.share")}
              </Button>
            </div>
            {pastedKey && (
              <p role="alert" className="text-sm text-[var(--destructive)]">
                {t("shared.keyInName")}
              </p>
            )}
            {error && (
              <p role="alert" className="text-sm text-[var(--destructive)]">
                {error}
              </p>
            )}
          </form>
        </div>

        <ul className="space-y-5 border-t border-[var(--glass-border-subtle)] pt-6 @[46rem]:border-l @[46rem]:border-t-0 @[46rem]:pl-10 @[46rem]:pt-0">
          {POINTS.map(({ key, icon: Icon }) => (
            <li key={key} className="flex items-start gap-3.5">
              <span
                aria-hidden="true"
                className="mt-0.5 grid h-8 w-8 shrink-0 place-items-center rounded-lg bg-[var(--glass-tab-bg)] text-[var(--color-text-secondary)]"
              >
                <Icon size={16} />
              </span>
              <div className="min-w-0 space-y-0.5">
                <p className="text-sm font-medium text-[var(--color-text-primary)]">
                  {t(`shared.point.${key}`)}
                </p>
                <p className="text-xs leading-relaxed text-[var(--color-text-secondary)]">
                  {t(`shared.point.${key}Hint`)}
                </p>
              </div>
            </li>
          ))}
        </ul>
      </div>
    </div>
  );
}
