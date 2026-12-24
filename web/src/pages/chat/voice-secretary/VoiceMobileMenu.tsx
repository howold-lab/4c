import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { Check, Maximize, Sparkles } from "lucide-react";
import { LcdIcon, ChevronDownIcon, VoiceMoreIcon } from "../../../components/Icons";
import { Button } from "../../../components/ui/button";
import { Popover, PopoverContent, PopoverTrigger } from "../../../components/ui/popover";
import type { VoiceSecretaryCaptureMode } from "./voiceSecretaryTypes";
import { VoicePromptAutoRefineOption } from "./VoicePromptAutoRefineOption";
import "./voiceMobileControls.css";

type Choice = { value: string; label: string };

type Props = {
  disabled: boolean;
  settingsLocked: boolean;
  open?: boolean;
  onOpenChange?: (open: boolean) => void;
  promptAutoRefine: boolean;
  onPromptAutoRefineChange: (enabled: boolean) => void;
  mode: VoiceSecretaryCaptureMode;
  modes: Array<{ key: VoiceSecretaryCaptureMode; label: string; description?: string }>;
  onModeChange?: (mode: VoiceSecretaryCaptureMode) => void;
  language: string;
  languageDisabled: boolean;
  languages: Choice[];
  onLanguageChange: (language: string) => void;
  optimizeLabel: string;
  optimizeDisabled: boolean;
  onOptimize: () => void;
  workspaceLabel: string;
  onWorkspace: () => void;
};

export function VoiceMobileMenu(props: Props) {
  const { open: controlledOpen, onOpenChange, disabled } = props;
  const { t } = useTranslation("chat");
  const [uncontrolledOpen, setUncontrolledOpen] = useState(false);
  const [languagesExpanded, setLanguagesExpanded] = useState(false);
  const open = controlledOpen !== undefined ? controlledOpen : uncontrolledOpen;
  const setOpen = (value: boolean) => {
    if (!value) setLanguagesExpanded(false);
    if (controlledOpen === undefined) setUncontrolledOpen(value);
    onOpenChange?.(value);
  };
  const triggerRef = useRef<HTMLButtonElement>(null);
  const choosingAction = useRef(false);
  useEffect(() => {
    if (disabled) {
      setLanguagesExpanded(false);
      if (controlledOpen === undefined) setUncontrolledOpen(false);
      onOpenChange?.(false);
    }
  }, [disabled, controlledOpen, onOpenChange]);
  useEffect(() => {
    const trigger = triggerRef.current;
    if (!open || !trigger) return;
    const observer = new ResizeObserver(() => {
      if (!trigger.getClientRects().length) {
        setLanguagesExpanded(false);
        if (controlledOpen === undefined) setUncontrolledOpen(false);
        onOpenChange?.(false);
      }
    });
    observer.observe(trigger);
    return () => observer.disconnect();
  }, [open, controlledOpen, onOpenChange]);
  const label = t("voiceSecretaryMobileOptions", { defaultValue: "Voice options" });
  const currentLanguageLabel =
    props.languages.find((item) => item.value === props.language)?.label ??
    props.languages[0]?.label ??
    "";
  const choose = (action: () => void) => {
    if (props.disabled) return;
    // Workspace and Document can open a modal. Give it a stable return target
    // and let it own focus after this popover closes.
    choosingAction.current = true;
    triggerRef.current?.focus();
    setOpen(false);
    action();
  };
  return (
    <div
      className="voice-mobile-only"
      data-voice-menu-open={open && !props.disabled ? "true" : undefined}
    >
      <Popover
        open={open && !props.disabled}
        onOpenChange={(value) => {
          choosingAction.current = false;
          setOpen(value);
        }}
      >
        <PopoverTrigger asChild>
          <Button
            ref={triggerRef}
            variant="ghost"
            size="iconTouch"
            className="h-[44px] w-9 text-[var(--color-text-muted)] hover:text-[var(--color-text-primary)] @min-[600px]/composer:h-8 @min-[600px]/composer:w-5"
            disabled={props.disabled}
            aria-label={label}
            title={label}
          >
            <VoiceMoreIcon size={15} className="@min-[600px]/composer:hidden" aria-hidden="true" />
            <ChevronDownIcon
              size={13}
              className="hidden @min-[600px]/composer:block"
              aria-hidden="true"
            />
          </Button>
        </PopoverTrigger>
        <PopoverContent
          align="start"
          side="top"
          collisionPadding={12}
          className="voice-mobile-menu"
          aria-label={label}
          onCloseAutoFocus={(event) => {
            if (choosingAction.current) event.preventDefault();
          }}
        >
          {props.onModeChange ? (
            <fieldset
              disabled={props.disabled || props.settingsLocked}
              className="min-w-0 space-y-0.5"
            >
              <legend className="sr-only">{t("voiceSecretaryModeSelector")}</legend>
              {props.modes.map((mode) => {
                const active = props.mode === mode.key;
                return (
                  <div
                    key={mode.key}
                    role="group"
                    aria-label={mode.label}
                    className={`rounded-lg transition-colors ${active ? "bg-[var(--glass-tab-bg)]" : "hover:bg-[var(--glass-tab-bg-hover)]"}`}
                  >
                    <button
                      type="button"
                      className="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left transition-colors pointer-coarse:min-h-11 focus-visible:outline-2 focus-visible:outline-[var(--color-border-focus)]"
                      aria-pressed={active}
                      onClick={() => choose(() => props.onModeChange?.(mode.key))}
                    >
                      <span className="flex min-w-0 flex-1 flex-col items-start">
                        <span className="text-[13px] font-medium leading-4 text-[var(--color-text-primary)]">
                          {mode.label}
                        </span>
                        {mode.description ? (
                          <span className="mt-0.5 text-[11px] leading-3.5 text-[var(--color-text-muted)]">
                            {mode.description}
                          </span>
                        ) : null}
                      </span>
                      {active ? (
                        <Check
                          size={14}
                          strokeWidth={2}
                          className="shrink-0 text-[var(--color-text-primary)]"
                          aria-hidden="true"
                        />
                      ) : null}
                    </button>
                    {mode.key === "prompt" ? (
                      <div className="px-2.5 pb-1">
                        <VoicePromptAutoRefineOption
                          checked={props.promptAutoRefine}
                          disabled={props.disabled || props.settingsLocked}
                          onChange={props.onPromptAutoRefineChange}
                        />
                      </div>
                    ) : null}
                  </div>
                );
              })}
            </fieldset>
          ) : null}

          <hr className="my-1.5 border-t border-[var(--glass-border-subtle)]" />

          <fieldset disabled={props.disabled || props.languageDisabled} className="min-w-0">
            <legend className="sr-only">{t("voiceSecretaryLanguage")}</legend>
            <button
              type="button"
              data-voice-language-toggle
              aria-expanded={languagesExpanded}
              onClick={() => setLanguagesExpanded((prev) => !prev)}
              className="flex w-full items-center justify-between gap-2 rounded-lg px-2.5 py-1.5 text-left text-xs transition-colors hover:bg-[var(--glass-tab-bg-hover)] pointer-coarse:min-h-10 focus-visible:outline-2 focus-visible:outline-[var(--color-border-focus)] disabled:opacity-50"
            >
              <span className="text-[var(--color-text-secondary)]">
                {t("voiceSecretaryLanguage")}
              </span>
              <span className="flex min-w-0 items-center gap-1 font-medium text-[var(--color-text-primary)]">
                <span className="truncate">{currentLanguageLabel}</span>
                <ChevronDownIcon
                  size={12}
                  className={`shrink-0 text-[var(--color-text-muted)] transition-transform ${languagesExpanded ? "rotate-180" : ""}`}
                  aria-hidden="true"
                />
              </span>
            </button>
            {languagesExpanded ? (
              <div className="mt-1 grid grid-cols-2 gap-1 px-1 pb-0.5" data-voice-language-grid>
                {props.languages.map((language) => {
                  const active = props.language === language.value;
                  return (
                    <button
                      key={language.value}
                      type="button"
                      aria-pressed={active}
                      onClick={() => choose(() => props.onLanguageChange(language.value))}
                      className={`flex min-w-0 items-center justify-between gap-1 rounded-md px-2 py-1 text-left text-xs transition-colors pointer-coarse:min-h-9 focus-visible:outline-2 focus-visible:outline-[var(--color-border-focus)] ${
                        active
                          ? "bg-[var(--glass-tab-bg-active)] font-medium text-[var(--color-text-primary)]"
                          : "text-[var(--color-text-secondary)] hover:bg-[var(--glass-tab-bg-hover)] hover:text-[var(--color-text-primary)]"
                      }`}
                    >
                      <span className="truncate">{language.label}</span>
                      {active ? <Check size={12} className="shrink-0" aria-hidden="true" /> : null}
                    </button>
                  );
                })}
              </div>
            ) : null}
          </fieldset>

          <hr className="my-1.5 border-t border-[var(--glass-border-subtle)]" />

          <div className="space-y-0.5">
            {props.mode === "prompt" ? (
              <Button
                variant="ghost"
                className="voice-mobile-choice"
                disabled={props.optimizeDisabled}
                onClick={() => choose(props.onOptimize)}
              >
                <LcdIcon icon={Sparkles} glyph="sparkles" size={14} className="shrink-0" />
                {props.optimizeLabel}
              </Button>
            ) : null}
            <Button
              variant="ghost"
              className="voice-mobile-choice"
              onClick={() => choose(props.onWorkspace)}
            >
              <LcdIcon icon={Maximize} glyph="maximize" size={14} className="shrink-0" />
              {props.workspaceLabel}
            </Button>
          </div>
        </PopoverContent>
      </Popover>
    </div>
  );
}
