import React, { useMemo } from "react";
import { computeHighlightRanges } from "../lib/fuzzy";

interface HighlightTextProps {
  text: string;
  query: string;
  className?: string;
}

/**
 * Renders `text` with matched substrings, CJK sub-tokens, and Pinyin hits
 * wrapped in `<mark className="search-hl">`.
 */
export const HighlightText: React.FC<HighlightTextProps> = ({ text, query, className }) => {
  const parts = useMemo(() => {
    if (!text || !query.trim()) return null;
    const ranges = computeHighlightRanges(text, query);
    if (ranges.length === 0) return null;

    const nodes: React.ReactNode[] = [];
    let cursor = 0;
    for (let i = 0; i < ranges.length; i++) {
      const [s, e] = ranges[i];
      if (s > cursor) {
        nodes.push(text.slice(cursor, s));
      }
      nodes.push(
        <mark key={`${s}-${e}-${i}`} className="search-hl">
          {text.slice(s, e)}
        </mark>
      );
      cursor = e;
    }
    if (cursor < text.length) {
      nodes.push(text.slice(cursor));
    }
    return nodes;
  }, [text, query]);

  if (!parts) {
    return className ? <span className={className}>{text}</span> : <>{text}</>;
  }
  return className ? <span className={className}>{parts}</span> : <>{parts}</>;
};
