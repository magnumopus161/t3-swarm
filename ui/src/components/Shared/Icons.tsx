interface IconProps {
  size?: number;
  className?: string;
}

function Svg({ size = 16, className, children }: IconProps & { children: preact.ComponentChildren }) {
  return (
    <svg
      width={size}
      height={size}
      viewBox="0 0 16 16"
      fill="none"
      stroke="currentColor"
      stroke-width="1.5"
      stroke-linecap="round"
      stroke-linejoin="round"
      aria-hidden="true"
      class={className}
    >
      {children}
    </svg>
  );
}

export const HexLogoIcon = (p: IconProps) => (
  <Svg {...p}>
    <path d="M8 1.5 13.5 4.7v6.6L8 14.5 2.5 11.3V4.7z" />
    <circle cx="8" cy="8" r="1.8" fill="currentColor" stroke="none" />
  </Svg>
);

export const ChevronDownIcon = (p: IconProps) => (
  <Svg {...p}>
    <path d="M4 6l4 4 4-4" />
  </Svg>
);

export const PauseIcon = (p: IconProps) => (
  <Svg {...p}>
    <rect x="4" y="3" width="3" height="10" rx="0.8" />
    <rect x="9" y="3" width="3" height="10" rx="0.8" />
  </Svg>
);

export const PlayIcon = (p: IconProps) => (
  <Svg {...p}>
    <path d="M4.5 3.2 12.5 8l-8 4.8z" fill="currentColor" stroke="none" />
  </Svg>
);

export const StepBackIcon = (p: IconProps) => (
  <Svg {...p}>
    <path d="M3.5 3.5v9" />
    <path d="M12.5 3.5 5.5 8l7 4.5z" />
  </Svg>
);

export const StepForwardIcon = (p: IconProps) => (
  <Svg {...p}>
    <path d="M12.5 3.5v9" />
    <path d="M3.5 3.5 10.5 8l-7 4.5z" />
  </Svg>
);

export const CloseIcon = (p: IconProps) => (
  <Svg {...p}>
    <path d="M4 4l8 8M12 4l-8 8" />
  </Svg>
);

export const MoreIcon = (p: IconProps) => (
  <Svg {...p}>
    <circle cx="3.5" cy="8" r="1.1" fill="currentColor" stroke="none" />
    <circle cx="8" cy="8" r="1.1" fill="currentColor" stroke="none" />
    <circle cx="12.5" cy="8" r="1.1" fill="currentColor" stroke="none" />
  </Svg>
);

export const AlertIcon = (p: IconProps) => (
  <Svg {...p}>
    <path d="M8 2.2 14 13H2z" />
    <path d="M8 6.3v3.2" />
    <circle cx="8" cy="11.4" r="0.6" fill="currentColor" stroke="none" />
  </Svg>
);

export const CheckIcon = (p: IconProps) => (
  <Svg {...p}>
    <path d="M3.2 8.2 6.5 11.5l6.3-6.8" />
  </Svg>
);

export const SunMoonIcon = (p: IconProps) => (
  <Svg {...p}>
    <circle cx="8" cy="8" r="3.5" />
    <path d="M8 1.5v1.3M8 13.2v1.3M1.5 8h1.3M13.2 8h1.3M3.4 3.4l.9.9M11.7 11.7l.9.9M12.6 3.4l-.9.9M4.3 11.7l-.9.9" />
  </Svg>
);

export const CopyIcon = (p: IconProps) => (
  <Svg {...p}>
    <rect x="5.5" y="5.5" width="7.5" height="7.5" rx="1.2" />
    <path d="M3 10.5V3.8A.8.8 0 0 1 3.8 3h6.7" />
  </Svg>
);

export const SendIcon = (p: IconProps) => (
  <Svg {...p}>
    <path d="M13.5 2.5 7 9" />
    <path d="M13.5 2.5 9.2 13.5 7 9 2.5 6.8z" />
  </Svg>
);

export const FitIcon = (p: IconProps) => (
  <Svg {...p}>
    <path d="M2.5 6V2.5H6M10 2.5h3.5V6M13.5 10v3.5H10M6 13.5H2.5V10" />
  </Svg>
);

export const ResetIcon = (p: IconProps) => (
  <Svg {...p}>
    <path d="M3 8a5 5 0 1 0 1.5-3.6L3 6" />
    <path d="M3 2.5V6h3.5" />
  </Svg>
);

export const ExternalLinkIcon = (p: IconProps) => (
  <Svg {...p}>
    <path d="M9.5 2.5h4v4" />
    <path d="M13.5 2.5 7.5 8.5" />
    <path d="M12.5 9.5v3a1 1 0 0 1-1 1h-8a1 1 0 0 1-1-1v-8a1 1 0 0 1 1-1h3" />
  </Svg>
);

export const SearchIcon = (p: IconProps) => (
  <Svg {...p}>
    <circle cx="7" cy="7" r="4.2" />
    <path d="M10.2 10.2 13.5 13.5" />
  </Svg>
);

export const SwitchIcon = (p: IconProps) => (
  <Svg {...p}>
    <path d="M3 5.5h9l-2.3-2.3" />
    <path d="M13 10.5H4l2.3 2.3" />
  </Svg>
);

export const TrashIcon = (p: IconProps) => (
  <Svg {...p}>
    <path d="M2.8 4.5h10.4" />
    <path d="M6 4.5V3h4v1.5" />
    <path d="M4.2 4.5 4.8 13a1 1 0 0 0 1 1h4.4a1 1 0 0 0 1-1l.6-8.5" />
  </Svg>
);

export const ArrowDownIcon = (p: IconProps) => (
  <Svg {...p}>
    <path d="M8 3v10" />
    <path d="M4 9l4 4 4-4" />
  </Svg>
);
