import { createFileRoute } from '@tanstack/react-router'
import { Card } from '@workshop/ui'

// Written inline, so the editor can't swap it in place and says so.
export const Route = createFileRoute('/reports')({
  component: () => (
    <Card>
      <h1 className="text-2xl font-bold">Reports</h1>
      <p>Nothing to show yet.</p>
    </Card>
  ),
})
