import { createRootRoute, Link, Outlet } from '@tanstack/react-router'
import { ClosingNotice } from '@workshop/notices'
import { tabs } from '../nav.ts'

export const Route = createRootRoute({ component: Layout })

function Layout() {
  return (
    <>
      <header className="border-b border-border">
        <nav className="mx-auto flex max-w-3xl items-center gap-4 p-4">
          <strong className="mr-auto">Tandem Workshop</strong>
          {tabs.map((t) => (
            <Link key={t.to} to={t.to} className="text-sm text-muted-foreground" activeProps={{ className: 'underline' }} activeOptions={{ exact: true }}>
              {t.label}
            </Link>
          ))}
        </nav>
      </header>
      <main className="mx-auto max-w-3xl p-4">
        <ClosingNotice />
        <Outlet />
      </main>
    </>
  )
}
