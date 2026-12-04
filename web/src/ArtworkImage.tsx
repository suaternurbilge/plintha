import { useState } from "react";

interface ArtworkImageProps {
  hash: string | null | undefined;
  size?: "thumb" | "full";
  alt: string;
  className?: string;
  variant?: "folder" | "album" | "track" | "hero";
}

export function ArtworkImage({
  hash,
  size = "thumb",
  alt,
  className = "",
  variant = "album",
}: ArtworkImageProps) {
  const [failedHash, setFailedHash] = useState<string | null>(null);
  const showImage = Boolean(hash) && failedHash !== hash;

  if (showImage && hash) {
    return (
      <img
        src={`/api/artwork/${hash}?size=${size}`}
        alt={alt}
        className={className}
        loading={size === "thumb" ? "lazy" : "eager"}
        decoding="async"
        onError={() => setFailedHash(hash)}
      />
    );
  }

  return (
    <div className={`art-placeholder ${className}`} aria-hidden="true">
      {variant === "folder" ? (
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6">
          <path d="M3 6.5A2.5 2.5 0 0 1 5.5 4H9l2 2.5h7.5A2.5 2.5 0 0 1 21 9v8.5A2.5 2.5 0 0 1 18.5 20h-13A2.5 2.5 0 0 1 3 17.5V6.5Z" />
        </svg>
      ) : (
        <svg viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="1.6">
          <circle cx="12" cy="12" r="8.5" />
          <circle cx="12" cy="12" r="2.2" />
        </svg>
      )}
    </div>
  );
}
