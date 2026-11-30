import { ISSUES, PROJECTS } from './sim'

export interface IssueRow {
  key: string
  title: string
  status: string | null
}

export interface ProjectRow {
  id: string
  key: string
  name: string
  avatar: string | null
}

export function searchIssues(query: string, project?: string): IssueRow[] {
  const q = query.toLowerCase()
  return ISSUES.filter((i) => !i.used && (!project || i.key.startsWith(`${project}-`)) && `${i.key} ${i.title}`.toLowerCase().includes(q)).map((i) => ({ key: i.key, title: i.title, status: 'To Do' }))
}

export function trackerProjects(query: string): ProjectRow[] {
  const q = query.toLowerCase()
  return PROJECTS.filter((p) => `${p.key} ${p.name}`.toLowerCase().includes(q)).map((p) => ({ ...p }))
}
