import type { ComponentChildren } from 'preact';
import { cva, type VariantProps } from 'class-variance-authority';
import { cn } from './utils';

const badgeVariants = cva('inline-flex items-center gap-1 rounded-full tabular-nums', {
  variants: {
    variant: {
      default: 'bg-primary text-primary-foreground',
      secondary: 'bg-muted text-muted-foreground',
      outline: 'border border-solid border-border text-foreground',
    },
  },
  defaultVariants: { variant: 'default' },
});

type BadgeProps = VariantProps<typeof badgeVariants> & {
  children: ComponentChildren;
  className?: string;
  title?: string;
};

export function Badge({ variant, className, ...props }: BadgeProps) {
  return <span data-slot="badge" class={cn(badgeVariants({ variant }), className)} {...props} />;
}
