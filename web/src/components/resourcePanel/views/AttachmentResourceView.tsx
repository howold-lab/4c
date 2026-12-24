import { useEffect, useRef, useState } from "react";
import { useTranslation } from "react-i18next";
import { DocumentPreview } from "../../messageBubble/DocumentPreview";
import { pauseOtherMessageMedia } from "../../messageBubble/messageMedia";
import { resolveSvgImageSource } from "../../messageBubble/svgImageSource";
import { GraphicViewer } from "../../viewer/GraphicViewer";
import type { AttachmentResource } from "../../../stores/useResourcePanelStore";

export type AttachmentResourceMedia = AttachmentResource["media"];

type AttachmentResourceViewProps = {
  media: AttachmentResourceMedia;
  href: string;
  title: string;
  isSvg: boolean;
  isDark: boolean;
  /** Shown alone as the selected tab; only then does a video start by itself. */
  active: boolean;
  /** On screen, alone or on a side of the split view; by default, when active. */
  visible?: boolean;
  /** Stable across an optimistic upload being replaced by its stored URL. */
  resourceKey: string;
  /** The host header for this visible copy, or null for an inactive tab. */
  actionsTarget?: HTMLElement | null;
  /** A click beside an image, for a host that closes on it. */
  onBlankClick?: () => void;
  /** Browse a neighboring attachment by dragging the fitted image. */
  onImageStep?: (delta: -1 | 1) => void;
  /** The neighbours' resource keys, so the dragged image can slide to one or give at an end. */
  imageStepEdges?: { previous?: string; next?: string };
  /** A document's source switch in the host bar's own key and icon sizes. */
  toggleButtonClassName?: string;
  toggleIconClassName?: string;
  /** 预览请求确认附件 404/410 缺失时通知外层隐藏无效下载操作。 */
  onMissingChange?: (missing: boolean) => void;
};

type SvgSource =
  | { href: string; src: string; isSvg: boolean }
  | { href: string; error: "failed" | "missing" };

/** Own an SVG's image URL independently of its virtualized source message. */
function ResourceImage({
  href,
  title,
  isSvg,
  resourceKey,
  onBlankClick,
  onImageStep,
  imageStepEdges,
  onMissingChange,
}: AttachmentResourceViewProps) {
  const { t } = useTranslation("chat");
  const [svg, setSvg] = useState<SvgSource | null>(null);

  useEffect(() => {
    if (!isSvg || !href) return undefined;
    const controller = new AbortController();
    let objectUrl = "";
    onMissingChange?.(false);
    void (async () => {
      try {
        const response = await fetch(href, {
          credentials: "same-origin",
          signal: controller.signal,
        });
        if (!response.ok) {
          if (controller.signal.aborted) return;
          const missing = response.status === 404 || response.status === 410;
          setSvg({ href, error: missing ? "missing" : "failed" });
          if (missing) onMissingChange?.(true);
          return;
        }
        const blob = await response.blob();
        const resolved = await resolveSvgImageSource(blob);
        if (controller.signal.aborted) return;
        if (resolved.kind === "raster") {
          objectUrl = URL.createObjectURL(resolved.blob);
          setSvg({ href, src: objectUrl, isSvg: false });
        } else {
          setSvg({ href, src: resolved.src, isSvg: true });
        }
      } catch {
        if (!controller.signal.aborted) setSvg({ href, error: "failed" });
      }
    })();
    return () => {
      controller.abort();
      if (objectUrl) URL.revokeObjectURL(objectUrl);
    };
  }, [href, isSvg, onMissingChange]);

  if (!href) {
    return (
      <p role="alert" className="p-4 text-sm">
        {t("imagePreviewUnavailable")}
      </p>
    );
  }
  if (isSvg) {
    if (!svg || svg.href !== href) {
      return (
        <p role="status" className="p-4 text-sm">
          {t("common:loading")}
        </p>
      );
    }
    if ("error" in svg) {
      return (
        <p role="alert" className="p-4 text-sm">
          {t(svg.error === "missing" ? "attachmentNotOnDevice" : "imagePreviewUnavailable")}
        </p>
      );
    }
    return (
      <GraphicViewer
        src={svg.src}
        alt={title}
        isSvg={svg.isSvg}
        resourceKey={resourceKey}
        onBlankClick={onBlankClick}
        onStep={onImageStep}
        stepEdges={imageStepEdges}
      />
    );
  }
  return (
    <GraphicViewer
      src={href}
      alt={title}
      resourceKey={resourceKey}
      onBlankClick={onBlankClick}
      onStep={onImageStep}
      stepEdges={imageStepEdges}
    />
  );
}

/** A hidden video keeps its playback position, but does not continue playing out of sight. */
function ResourceVideo({ href, title, active, visible = active }: AttachmentResourceViewProps) {
  const { t } = useTranslation("chat");
  const video = useRef<HTMLVideoElement>(null);
  const [failedHref, setFailedHref] = useState("");
  useEffect(() => {
    if (!visible) video.current?.pause();
  }, [visible]);
  if (failedHref === href) {
    return (
      <p role="alert" className="p-4 text-sm">
        {t("videoPlaybackUnavailable")}
      </p>
    );
  }
  return (
    <video
      ref={video}
      src={href}
      controls
      autoPlay={active}
      playsInline
      preload="metadata"
      data-message-media
      onPlay={pauseOtherMessageMedia}
      aria-label={title}
      className="h-full w-full bg-black object-contain"
      onError={() => setFailedHref(href)}
    />
  );
}

/** Renders an attachment without owning the surrounding panel or its tab state. */
export function AttachmentResourceView(props: AttachmentResourceViewProps) {
  const { t } = useTranslation("chat");
  if (props.media === "image") return <ResourceImage {...props} />;
  if (props.media === "video") return <ResourceVideo {...props} />;
  return (
    <DocumentPreview
      kind={props.media}
      href={props.href}
      title={props.title}
      isDark={props.isDark}
      failedText={t("documentPreviewFailed")}
      missingText={t("attachmentNotOnDevice")}
      onMissingChange={props.onMissingChange}
      actionsTarget={props.actionsTarget}
      toggleButtonClassName={props.toggleButtonClassName}
      toggleIconClassName={props.toggleIconClassName}
    />
  );
}
