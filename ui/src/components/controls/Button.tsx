import { forwardRef } from 'preact/compat';
import type { JSX } from 'preact';
import { cva, type VariantProps } from 'class-variance-authority';
import { cn } from './utils';

export const buttonVariants = cva(
  'inline-flex items-center gap-1.5 whitespace-nowrap rounded-md border border-solid text-[13px] font-medium transition-colors focus-visible:outline-2 focus-visible:outline-offset-2 focus-visible:outline-ring disabled:pointer-events-none disabled:opacity-50 [&_svg]:shrink-0',
  {
    variants: {
      variant: {
        default: 'border-transparent bg-primary text-primary-foreground hover:bg-primary/90',
        outline: 'border-border bg-background text-foreground hover:bg-muted',
        ghost: 'border-transparent bg-transparent text-foreground hover:bg-muted',
        destructive: 'border-border bg-transparent text-destructive hover:bg-destructive/10',
        plain: 'border-transparent',
      },
      size: {
        default: 'h-8 shrink-0 justify-center px-3',
        sm: 'h-7 shrink-0 justify-center px-2',
        icon: 'size-7 shrink-0 justify-center p-0',
        plain: '',
      },
    },
    defaultVariants: { variant: 'default', size: 'default' },
  },
);

type ButtonProps = Omit<JSX.ButtonHTMLAttributes<HTMLButtonElement>, 'class' | 'className'> &
  VariantProps<typeof buttonVariants> & { className?: string };

export const Button = forwardRef<HTMLButtonElement, ButtonProps>(
  ({ className, variant, size, type = 'button', ...props }, ref) => (
    <button
      ref={ref}
      type={type}
      data-slot="button"
      class={cn(buttonVariants({ variant, size }), className)}
      {...props}
    />
  ),
);
